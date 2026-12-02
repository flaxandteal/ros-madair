#!/usr/bin/env python3
"""kb: your only door to the game.

  kb tools                     the knowledge base's own instructions and its tool list (read once)
  kb <tool> '<json arguments>' call a knowledge-base tool, e.g.  kb find '{"name": "Gallow Hill"}'
  kb next                      the keeper's next beat of the scene
  kb act <check> '<text>'      give your answer / action for a check the keeper set (e.g. kb act c2.1 '...')
"""
# Session-test wrapper (2026-12-02). A COPY of this file sits in each run directory, outside the
# repository, as `kb`; the run's `.cfg.json` says which server to start (one stdio process per
# call), which arm this is (rm | nomem | notes), and which scene or quiz is being played. Every
# call is logged to calls.jsonl with wall time, the server's own time and the bytes returned.
# It also plays the KEEPER: `kb next` hands out the scene's beats one at a time and only after
# every check of the beat before has been answered with `kb act`.
import sys, json, subprocess, time, os, re

RUN = os.path.dirname(os.path.abspath(sys.argv[0]))
CFG = json.load(open(os.path.join(RUN, ".cfg.json")))
LOG = os.path.join(RUN, "calls.jsonl")
NOTES = os.path.join(RUN, "notes.md")
EXTRA = {"notes": "  kb notes read                print your notes file\n  kb notes add '<text>'        append a line or paragraph to your notes file\n",
         "quiz": "  kb answer <Q> '<text>'       give your answer to a quiz question (e.g. kb answer Q3 '...')\n"}


def log(rec):
    rec.update(t=round(time.time(), 2), arm=CFG["arm"], player=CFG["player"], phase=CFG["phase"])
    with open(LOG, "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


def usage():
    out = __doc__
    if CFG["arm"] == "notes":
        out += EXTRA["notes"]
    if CFG["phase"].startswith("quiz"):
        out = out.replace("  kb next                      the keeper's next beat of the scene\n", "") \
                 .replace("  kb act <check> '<text>'      give your answer / action for a check the keeper set (e.g. kb act c2.1 '...')\n", "") + EXTRA["quiz"]
    print(out)
    sys.exit(2)


def state_path():
    return os.path.join(RUN, ".keeper", CFG["phase"] + ".state.json")


def load_state():
    try:
        return json.load(open(state_path()))
    except FileNotFoundError:
        return {"beat": -1, "answered": [], "calls": 0}


def save_state(s):
    json.dump(s, open(state_path(), "w"))


def beats():
    return json.load(open(os.path.join(RUN, ".keeper", CFG["phase"] + ".json")))


def keeper_next():
    s, bs = load_state(), beats()
    if s["beat"] >= 0:
        missing = [c["id"] for c in bs[s["beat"]]["checks"] if c["id"] not in s["answered"]]
        if missing:
            print("The keeper waits. Answer first, with `kb act <check> '<text>'`: " + ", ".join(missing))
            log({"kind": "next", "beat": bs[s["beat"]]["id"], "refused": missing})
            return
    if s["beat"] + 1 >= len(bs):
        print("THE SCENE IS OVER. Make sure everything you learnt in it is kept (it will not be in your head "
              "next scene), then stop and give your final message.")
        log({"kind": "next", "beat": "end"})
        return
    s["beat"] += 1
    save_state(s)
    b = bs[s["beat"]]
    out = "BEAT %s\n%s\n" % (b["id"], b["text"])
    for c in b["checks"]:
        out += "\nCHECK %s: %s\n  (answer with: kb act %s '<your answer, in character or plainly>')" % (c["id"], c["text"], c["id"])
    if not b["checks"]:
        out += "\n(no check in this beat)"
    print(out)
    log({"kind": "next", "beat": b["id"], "bytes": len(out.encode())})


def keeper_act(cid, text):
    s, bs = load_state(), beats()
    if s["beat"] < 0:
        print("No beat has been given yet: `kb next`.")
        return
    ids = [c["id"] for c in bs[s["beat"]]["checks"]]
    if cid not in ids:
        print("There is no check %s in the current beat (its checks: %s)." % (cid, ", ".join(ids) or "none"))
        return
    if cid not in s["answered"]:
        s["answered"].append(cid)
        save_state(s)
    log({"kind": "act", "beat": bs[s["beat"]]["id"], "check": cid, "text": text})
    print("noted: " + cid)


def quiz_answer(qid, text):
    log({"kind": "answer", "q": qid, "text": text})
    print("noted: " + qid)


def notes(args):
    if CFG["arm"] != "notes":
        print("no such command")
        sys.exit(2)
    if args[:1] == ["read"]:
        text = open(NOTES).read() if os.path.exists(NOTES) else ""
        print(text if text.strip() else "(your notes file is empty)")
        log({"kind": "notes", "op": "read", "bytes": len(text.encode())})
    elif args[:1] == ["add"] and len(args) > 1 and args[1].strip():
        if CFG["phase"].startswith("quiz"):
            print("the notes file is read-only during a quiz")
            return
        with open(NOTES, "a") as f:
            f.write(args[1].rstrip() + "\n")
        print("added (%d bytes in the file now)" % os.path.getsize(NOTES))
        log({"kind": "notes", "op": "add", "text": args[1], "size": os.path.getsize(NOTES)})
    else:
        usage()


def server(tool, argtext):
    msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize",
             "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"}]
    args = None
    if tool == "tools":
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
    else:
        try:
            args = json.loads(argtext) if argtext and argtext.strip() else {}
        except json.JSONDecodeError as e:
            print("arguments are not valid JSON:", e)
            log({"kind": "badjson", "tool": tool, "raw": argtext})
            sys.exit(2)
        s = load_state()
        if s["calls"] >= CFG["cap"]:
            print("Your call budget for this %s is used up (%d knowledge-base calls). Answer what remains from what "
                  "you have and finish." % ("quiz" if CFG["phase"].startswith("quiz") else "scene", CFG["cap"]))
            log({"kind": "capped", "tool": tool, "arguments": args})
            sys.exit(1)
        s["calls"] += 1
        save_state(s)
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}})
    t0 = time.time()
    p = subprocess.run([CFG["bin"]] + CFG["server_args"],
                       input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True)
    ms = round((time.time() - t0) * 1000)
    out = init = None
    for line in p.stdout.splitlines():
        try:
            d = json.loads(line)
        except Exception:
            continue
        if d.get("id") == 2:
            out = d
        elif d.get("id") == 1:
            init = d
    m = re.search(r"%s \w+ in (\d+) ms" % re.escape(tool), p.stderr)
    s = load_state()
    bs = beats() if not CFG["phase"].startswith("quiz") else []
    rec = {"kind": "tools" if tool == "tools" else "tool", "ms": ms, "server_ms": int(m.group(1)) if m else None,
           "tool": tool, "arguments": args, "exit": p.returncode,
           "beat": bs[s["beat"]]["id"] if bs and s["beat"] >= 0 else None}
    if out is None:
        print("no reply from the server")
        rec.update(is_error=True, result=None, raw_stdout=p.stdout[-2000:], stderr=p.stderr[-2000:])
        log(rec)
        sys.exit(1)
    res = out.get("result", out.get("error"))
    text = res["content"][0]["text"] if isinstance(res, dict) and res.get("content") else json.dumps(res, ensure_ascii=False)
    if tool == "tools":
        text = "SERVER INSTRUCTIONS:\n" + init["result"].get("instructions", "") + "\n\nTOOLS:\n" + text
    print(text)
    rec.update(is_error=bool(isinstance(res, dict) and res.get("isError")) or "error" in out, result=text,
               bytes=len(text.encode()))
    if rec["is_error"] or p.returncode:
        rec["stderr"] = p.stderr[-1500:]
    log(rec)


def main():
    a = sys.argv[1:]
    if not a:
        usage()
    quiz = CFG["phase"].startswith("quiz")
    if a[0] == "next" and not quiz:
        keeper_next()
    elif a[0] == "act" and not quiz:
        if len(a) < 3 or not a[2].strip():
            usage()
        keeper_act(a[1], a[2])
    elif a[0] == "answer" and quiz:
        if len(a) < 3 or not a[2].strip():
            usage()
        quiz_answer(a[1], a[2])
    elif a[0] == "notes":
        notes(a[1:])
    elif a[0] in ("-h", "--help", "help"):
        usage()
    else:
        server(a[0], a[1] if len(a) > 1 else None)


main()

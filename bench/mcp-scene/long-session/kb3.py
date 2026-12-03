#!/usr/bin/env python3
"""kb: your only door to the game.

  kb tools                     the knowledge base's own instructions and its tool list (read once)
  kb <tool> '<json arguments>' call a knowledge-base tool, e.g.  kb find '{"name": "Gallow Hill"}'
  kb next                      the keeper's next beat of the scene
  kb act <check> '<text>'      give your answer / action for a check the keeper set (e.g. kb act c2.1 '...')
"""
# Long-session wrapper (2026-12-03), after ../session/kb.py. A COPY of this file sits in each run
# directory, outside the repository, as `kb`; the run's `.cfg.json` says which server to start
# (one stdio process per call), which arm this is (A notes | B rm | C rm + jots), and which phase
# is being played (sceneN | consolN | quiz). Every call is logged to calls.jsonl with wall time,
# the server's own time and the bytes returned. It also plays the KEEPER: `kb next` hands out the
# scene's beats one at a time and only after every check of the beat before has been answered.
#
# Added to the earlier wrapper:
#   arm A   `kb notes write '<text>'` replaces the notes file; the file is capped (cfg notes_cap)
#           and a write or add that would pass the cap is refused, leaving the file as it was.
#   arm C   `kb jot '<record name>' '<text>'` (scenes): a quick note against a record, kept by the
#           harness, not by the knowledge base, until the consolidation pass files it.
#   consol  `kb jots`, `kb filed <n> <typed|prose|already|dropped> '<where>'`, `kb gist '<text>'`.
import sys, json, subprocess, time, os, re

RUN = os.path.dirname(os.path.abspath(sys.argv[0]))
CFG = json.load(open(os.path.join(RUN, ".cfg.json")))
ROOT = CFG.get("root", RUN)                    # a quiz runs in a sub-directory; notes are copied into it
LOG = os.path.join(RUN, "calls.jsonl")
NOTES = os.path.join(RUN, "notes.md")
JOTS = os.path.join(ROOT, "jots.jsonl")
PHASE = CFG["phase"]
QUIZ, CONSOL = PHASE.startswith("quiz"), PHASE.startswith("consol")
SCENE = not QUIZ and not CONSOL
LINES = {
    "next": "  kb next                      the keeper's next beat of the scene\n",
    "act": "  kb act <check> '<text>'      give your answer / action for a check the keeper set (e.g. kb act c2.1 '...')\n",
    "notes_r": "  kb notes read                print your notes file\n",
    "notes_w": "  kb notes add '<text>'        append a line or paragraph to your notes file\n"
               "  kb notes write '<text>'      REPLACE your whole notes file with <text>\n",
    "jot": "  kb jot '<record name>' '<text>'   a quick note against a person, place, thing or group (filed after the scene)\n",
    "answer": "  kb answer <Q> '<text>'       give your answer to a quiz question (e.g. kb answer C3 '...')\n",
    "consol": "  kb jots                      the quick notes of the scene just played, numbered\n"
              "  kb filed <n> <typed|prose|already|dropped> '<where it went>'   say what you did with jot n\n"
              "  kb gist '<text>'             the gist of the scene (at most %d characters); do this last\n",
}


def log(rec):
    rec.update(t=round(time.time(), 2), arm=CFG["arm"], run=CFG["run"], phase=PHASE)
    with open(LOG, "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


def usage():
    out = __doc__
    if not SCENE:
        out = out.replace(LINES["next"], "").replace(LINES["act"], "")
    if CFG["arm"] == "A":
        out += LINES["notes_r"] + (LINES["notes_w"] if SCENE else "")
    if CFG["arm"] == "C" and SCENE:
        out += LINES["jot"]
    if QUIZ:
        out += LINES["answer"]
    if CONSOL:
        out += LINES["consol"] % CFG["gist_cap"]
    print(out)
    sys.exit(2)


def state_path():
    return os.path.join(RUN, ".keeper", PHASE + ".state.json")


def load_state():
    try:
        return json.load(open(state_path()))
    except FileNotFoundError:
        return {"beat": -1, "answered": [], "calls": 0}


def save_state(s):
    json.dump(s, open(state_path(), "w"))


def beats():
    return json.load(open(os.path.join(RUN, ".keeper", PHASE + ".json")))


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


def current_beat():
    if not SCENE:
        return None
    s, bs = load_state(), beats()
    return bs[s["beat"]]["id"] if s["beat"] >= 0 else None


def notes(args):
    if CFG["arm"] != "A":
        print("no such command")
        sys.exit(2)
    cap = CFG["notes_cap"]
    old = open(NOTES).read() if os.path.exists(NOTES) else ""
    if args[:1] == ["read"]:
        print(old if old.strip() else "(your notes file is empty)")
        print("[%d of %d characters used]" % (len(old), cap))
        log({"kind": "notes", "op": "read", "chars": len(old)})
    elif args[:1] in (["add"], ["write"]) and len(args) > 1 and args[1].strip():
        if not SCENE:
            print("the notes file is read-only now")
            return
        new = (old + args[1].rstrip() + "\n") if args[0] == "add" else (args[1].rstrip() + "\n")
        if len(new) > cap:
            print("REFUSED, nothing was changed: the file would be %d characters and it holds at most %d "
                  "(it is %d now). Rewrite the whole file shorter with `kb notes write`, keeping what will "
                  "matter later." % (len(new), cap, len(old)))
            log({"kind": "notes", "op": args[0], "refused": True, "would_be": len(new), "chars": len(old), "text": args[1]})
            return
        with open(NOTES, "w") as f:
            f.write(new)
        print("%s (%d of %d characters used)" % ("added" if args[0] == "add" else "written", len(new), cap))
        log({"kind": "notes", "op": args[0], "text": args[1], "chars": len(new), "beat": current_beat()})
    else:
        usage()


def jot(args):
    if CFG["arm"] != "C" or not SCENE:
        print("no such command")
        sys.exit(2)
    if len(args) < 2 or not args[0].strip() or not args[1].strip():
        usage()
    rec = {"scene": int(PHASE[5:]), "beat": current_beat(), "about": args[0].strip(), "text": args[1].strip(), "t": round(time.time(), 2)}
    with open(JOTS, "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")
    print("jotted against %r (it will be filed after the scene; until then it is not in the knowledge base)" % rec["about"])
    log({"kind": "jot", "about": rec["about"], "text": rec["text"], "beat": rec["beat"]})


def scene_jots():
    n = int(PHASE[6:])
    out = []
    if os.path.exists(JOTS):
        for line in open(JOTS):
            j = json.loads(line)
            if j["scene"] == n:
                out.append(j)
    return out


def consol(cmd, args):
    js = scene_jots()
    st = load_state()
    st.setdefault("filed", {})
    if cmd == "jots":
        if not js:
            print("(no quick notes were made in this scene)")
        for i, j in enumerate(js, 1):
            print("%d. [beat %s] about %r: %s" % (i, j["beat"], j["about"], j["text"]))
        log({"kind": "jots", "n": len(js)})
    elif cmd == "filed":
        if len(args) < 3 or not args[0].isdigit() or args[1] not in ("typed", "prose", "already", "dropped"):
            usage()
        i = int(args[0])
        if not 1 <= i <= len(js):
            print("there is no jot %d (there are %d)" % (i, len(js)))
            return
        st["filed"][str(i)] = {"how": args[1], "where": args[2]}
        save_state(st)
        log({"kind": "filed", "jot": i, "how": args[1], "where": args[2], "about": js[i - 1]["about"], "text": js[i - 1]["text"]})
        print("noted: jot %d %s" % (i, args[1]))
    elif cmd == "gist":
        if not args or not args[0].strip():
            usage()
        missing = [str(i) for i in range(1, len(js) + 1) if str(i) not in st["filed"]]
        if missing:
            print("REFUSED: say first what you did with jot(s) " + ", ".join(missing) + " (`kb filed`).")
            return
        text = " ".join(args[0].split())
        if len(text) > CFG["gist_cap"]:
            print("REFUSED: the gist is %d characters and may be at most %d." % (len(text), CFG["gist_cap"]))
            log({"kind": "gist", "refused": True, "chars": len(text)})
            return
        with open(os.path.join(ROOT, "gist.txt"), "w") as f:
            f.write(text + "\n")
        log({"kind": "gist", "text": text, "chars": len(text)})
        print("gist kept (%d characters). You are done." % len(text))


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
            print("Your call budget for this %s is used up (%d knowledge-base calls). Finish with what you have."
                  % ("quiz" if QUIZ else "pass" if CONSOL else "scene", CFG["cap"]))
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
    rec = {"kind": "tools" if tool == "tools" else "tool", "ms": ms, "server_ms": int(m.group(1)) if m else None,
           "tool": tool, "arguments": args, "exit": p.returncode, "beat": current_beat()}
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
    if a[0] == "brief":
        print(open(os.path.join(RUN, ".keeper", PHASE + ".brief.txt")).read())
        log({"kind": "brief"})
    elif a[0] == "next" and SCENE:
        keeper_next()
    elif a[0] == "act" and SCENE:
        if len(a) < 3 or not a[2].strip():
            usage()
        keeper_act(a[1], a[2])
    elif a[0] == "answer" and QUIZ:
        if len(a) < 3 or not a[2].strip():
            usage()
        log({"kind": "answer", "q": a[1], "text": a[2]})
        print("noted: " + a[1])
    elif a[0] == "notes":
        notes(a[1:])
    elif a[0] == "jot":
        jot(a[1:])
    elif a[0] in ("jots", "filed", "gist") and CONSOL:
        consol(a[0], a[1:])
    elif a[0] in ("-h", "--help", "help"):
        usage()
    else:
        server(a[0], a[1] if len(a) > 1 else None)


main()

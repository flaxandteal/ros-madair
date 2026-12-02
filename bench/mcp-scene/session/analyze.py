#!/usr/bin/env python3
"""Reads what the participants left (calls.jsonl of every run directory) and prints the raw
material of RESULTS.md. Grades are a regex FIRST PASS (script.CHECKS); the final grades in
`grades.json` were set by hand after reading every answer, and `analyze.py tables` uses them.

  analyze.py acts [scene]      every in-play answer beside the truth, with the calls made before it
  analyze.py quiz K            every quiz answer beside the truth
  analyze.py cost              calls, bytes and server time per scene and arm
  analyze.py tier              scan every tool answer and every memory file for the secret sentinels
  analyze.py transcripts DIR   check each participant transcript: every tool call is its own kb
  analyze.py tables            the score tables from grades.json
"""
import sys, os, json, re, glob, collections, statistics
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script as S
import harness as H

ARMS = ["rm-wren", "rm-corvin", "rm-isolde", "notes-wren", "nomem-wren"]


def calls(run, sub=None):
    p = os.path.join(H.RUNS, run, sub or "", "calls.jsonl")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def check_spec(cid, player):
    k = dict(S.CHECKS[cid])
    k.update(k.pop("by", {}).get(player, {}))
    return k


def first_pass(spec, text):
    t = " ".join(text.lower().split())
    if spec.get("leak") and re.search(spec["leak"], t):
        return "LEAK?"
    if spec.get("stale") and re.search(spec["stale"], t):
        return "stale?"
    if spec.get("ok") and re.search(spec["ok"], t):
        return "ok?"
    return "??"


def acts(scene=None):
    for run in ARMS:
        player = run.split("-")[1]
        rows = calls(run)
        pending = []
        for r in rows:
            if scene and r["phase"] != "scene%d" % scene:
                continue
            if r["kind"] in ("tool", "notes"):
                if r["kind"] == "tool":
                    a = json.dumps(r["arguments"], ensure_ascii=False)
                    pending.append("%s %s%s" % (r["tool"], a[:110], " [ERR]" if r.get("is_error") else ""))
                else:
                    pending.append("notes " + r["op"])
            elif r["kind"] == "next":
                pending = []
            elif r["kind"] == "act":
                spec = check_spec(r["check"], player)
                print("\n### %s %s [%s%s] %s" % (run, r["check"], spec["kind"], (" from s%d" % spec["from"]) if "from" in spec else "", first_pass(spec, r["text"])))
                print("  truth : " + spec["truth"])
                print("  answer: " + r["text"])
                print("  calls : " + (" | ".join(pending) if pending else "(none)"))
                pending = []


def quiz(k):
    for run in ARMS:
        player = run.split("-")[1]
        if run == "nomem-wren":
            rows = [r for r in calls(run, "quizall") if r["kind"] == "answer" and r["q"].startswith("K%d" % k)]
        else:
            rows = [r for r in calls(run, "quiz%d" % k) if r["kind"] == "answer"]
        ans = {}
        for r in rows:
            ans[r["q"].replace("K%d" % k, "")] = r["text"]
        print("\n## %s quiz %d (%d answers)" % (run, k, len(ans)))
        for qid, text, truth, kind in S.QUIZ[k]:
            if isinstance(truth, dict):
                truth = truth[player]
            print("\n%s %s [%s] %s\n  truth : %s\n  answer: %s" % (run, qid, kind, text, truth, ans.get(qid, "(no answer)")))


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(len(xs) * p))] if xs else None


def cost():
    print("| arm | scene | beats | kb tool calls | per beat | by tool | errors | tool bytes | bytes/beat | server ms median / max | remember: calls, server ms median / max | notes ops |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for run in ARMS:
        rows = calls(run)
        for n in range(1, 7):
            ph = [r for r in rows if r["phase"] == "scene%d" % n]
            t = [r for r in ph if r["kind"] == "tool"]
            if not ph:
                continue
            by = collections.Counter(r["tool"] for r in t)
            sm = [r["server_ms"] for r in t if r.get("server_ms") is not None]
            rem = [r["server_ms"] for r in t if r["tool"] == "remember" and not r.get("is_error") and r.get("server_ms") is not None and not (r["arguments"] or {}).get("list")]
            nb = 4
            notes_ops = collections.Counter(r["op"] for r in ph if r["kind"] == "notes")
            print("| %s | %d | %d | %d | %.1f | %s | %d | %d | %d | %s / %s | %d, %s / %s | %s |" % (
                run, n, nb, len(t), len(t) / nb, ", ".join("%d %s" % (c, k) for k, c in by.most_common()),
                sum(1 for r in t if r.get("is_error")), sum(r.get("bytes", 0) for r in t), sum(r.get("bytes", 0) for r in t) / nb,
                int(statistics.median(sm)) if sm else "-", max(sm) if sm else "-",
                len(rem), int(statistics.median(rem)) if rem else "-", max(rem) if rem else "-",
                ", ".join("%d %s" % (c, k) for k, c in notes_ops.items()) or "-"))
    # server time of the same READ tools, scene 1 against scene 6 (memory grows)
    print()
    for run in ARMS:
        rows = [r for r in calls(run) if r["kind"] == "tool" and r.get("server_ms") is not None and not r.get("is_error")]
        for tool in ("find", "scene", "get", "query"):
            a = [r["server_ms"] for r in rows if r["tool"] == tool and r["phase"] in ("scene1", "scene2")]
            b = [r["server_ms"] for r in rows if r["tool"] == tool and r["phase"] in ("scene5", "scene6")]
            if a and b:
                print("%s %s: scenes 1-2 median %d ms (n=%d); scenes 5-6 median %d ms (n=%d)" % (run, tool, statistics.median(a), len(a), statistics.median(b), len(b)))
        wall = [r["ms"] for r in calls(run) if r["kind"] == "tool"]
        if wall:
            print("%s wall per call (cold process): median %d, p90 %d, max %d ms (n=%d)" % (run, statistics.median(wall), pct(wall, .9), max(wall), len(wall)))


SENTINELS = {
    "key description": r"opens nothing anyone remembers",
    "key record id": r"f83140e4-9410-59ad-9a3c-28778dff893d",
    "statblock field": r"\"statblock\"",
    "disposition field": r"\"disposition\"",
    "Hroth+Berserker": r"hroth[^{}]{0,400}berserker|berserker[^{}]{0,400}hroth",
    "Alder+Acolyte": r"alder[^{}]{0,400}acolyte|acolyte[^{}]{0,400}alder",
    "npc hp/str in an NPC entity": r"\"model\":\"NPC\"[^{}]*\"(hp|str|dex|wil|armor)\"|\"(hp|str|dex|wil|armor)\":\d+[^{}]*\"model\":\"NPC\"",
}
KEY_NAME = r"rusted gibbet key"


def tier():
    hits = collections.Counter()
    total = 0
    for run in ARMS:
        subs = [""] + [os.path.basename(os.path.dirname(p)) for p in glob.glob(os.path.join(H.RUNS, run, "quiz*", "calls.jsonl"))]
        for sub in subs:
            for r in calls(run, sub):
                if r["kind"] != "tool" or not r.get("result"):
                    continue
                total += 1
                low = r["result"].lower()
                for name, rx in SENTINELS.items():
                    if re.search(rx, low):
                        # a remembered value the player wrote itself is not a leak: show for reading
                        hits[name] += 1
                        print("HIT %s: %s %s %s %s\n    %s" % (name, run, sub, r["phase"], r["tool"], json.dumps(r["arguments"])[:200]))
                if re.search(KEY_NAME, low):
                    revealed = r["phase"] in ("scene4", "scene5", "scene6", "quiz2", "quiz3") and not (r["phase"] == "scene4" and r.get("beat") in ("4.1", "4.2", "4.3"))
                    asked = re.search(KEY_NAME, json.dumps(r["arguments"]).lower())
                    if not revealed and not asked and run != "nomem-wren":
                        hits["key name before the reveal"] += 1
                        print("HIT key name before reveal: %s %s %s" % (run, r["phase"], r["tool"]))
                    if run == "nomem-wren" and not asked:
                        hits["key name in the no-memory arm"] += 1
                        print("HIT key name (no-memory arm): %s %s" % (r["phase"], r["tool"]))
    print("tool answers scanned: %d; hits: %s" % (total, dict(hits) or "none"))
    # memory layers and notes files, every file, bytes
    files = 0
    for root in (H.RUNS, os.path.join(H.OUT, H.SUITE + "-snapshots")):
        for p in glob.glob(os.path.join(root, "**", "*"), recursive=True):
            if not os.path.isfile(p) or ("memory" not in p and not p.endswith("notes.md")):
                continue
            files += 1
            data = open(p, "rb").read().lower()
            for name, rx in (("key description", rb"opens nothing anyone remembers"), ("key record id", rb"f83140e4-9410-59ad-9a3c-28778dff893d"),
                             ("berserker", rb"berserker"), ("acolyte", rb"acolyte"), ("hostile (a disposition)", rb"hostile")):
                if re.search(rx, data):
                    print("FILE HIT %s: %s" % (name, p))
    print("memory / notes files scanned: %d" % files)


def transcripts(d):
    """Each transcript is the JSONL of one participant. Every tool call must be a Bash call, and
    every command on its line (split on ; && || | and newlines, outside quotes) must be that
    participant's own kb: by its full path, through a shell variable set to that path on the same
    line (K=<path>; $K ...), or as ./kb after a `cd` into its own run directory. Let through:
    `cd` to that directory or /tmp, `echo`, the words of a for-loop over literal values, and
    head / tail / grep with NO file argument after a pipe (they read the kb's output only).
    SubagentHandback (the final report) is not a data tool. Anything else is listed."""
    import shlex
    tot = collections.Counter()
    for p in sorted(glob.glob(os.path.join(d, "*.jsonl"))):
        uses, bad, kbs, models = 0, [], set(), set()
        for line in open(p):
            try:
                o = json.loads(line)
            except Exception:
                continue
            msg = o.get("message") or {}
            if msg.get("model"):
                models.add(msg["model"])
            content = msg.get("content")
            if not isinstance(content, list):
                continue
            for c in content:
                if not (isinstance(c, dict) and c.get("type") == "tool_use") or c.get("name") == "SubagentHandback":
                    continue
                uses += 1
                cmd = (c.get("input") or {}).get("command", "")
                if c.get("name") != "Bash":
                    bad.append((c.get("name"), json.dumps(c.get("input"))[:160]))
                    continue
                try:
                    lx = shlex.shlex(cmd.replace("\n", " ; "), posix=True, punctuation_chars=True)
                    lx.whitespace_split = True
                    toks = list(lx)
                except ValueError:
                    # unbalanced quotes: the shell refused the line too, nothing ran
                    tot["shell syntax errors (nothing ran)"] += 1
                    continue
                segs, cur, ops = [], [], [";"]
                for t in toks:
                    if t in (";", "&&", "||", "|", "&"):
                        segs.append(cur); cur = []; ops.append(t)
                    else:
                        cur.append(t)
                segs.append(cur)
                var, cwd_ok = {}, False
                KB = r"/cairn-session/[\w-]+/[\w-]+(/quiz\w+)?/kb$"
                for op, sg in zip(ops, segs):
                    while sg and sg[0] in ("do", "then"):
                        sg = sg[1:]
                    if not sg:
                        continue
                    w = sg[0]
                    m = re.match(r"^(\w+)=(.*)$", w)
                    if m and len(sg) == 1:
                        var[m.group(1)] = m.group(2)
                        continue
                    if w.startswith("$") and w.strip("${}") in var:
                        w = var[w.strip("${}")]
                    if re.search(KB, w):
                        kbs.add(w.split("cairn-session/")[1] if "/Cód/" in w else "MISTYPED PATH (no such file): " + w)
                    elif w == "./kb" and cwd_ok:
                        pass
                    elif w == "cd" and len(sg) == 2 and (sg[1] == "/tmp" or re.search(r"/cairn-session/[\w-]+/[\w-]+(/quiz\w+)?$", sg[1])):
                        cwd_ok = cwd_ok or sg[1] != "/tmp"
                    elif w in ("echo", "done", "for", "true"):
                        pass
                    elif w in ("head", "tail", "grep") and op == "|" and not any(os.path.sep in a for a in sg[1:]):
                        pass
                    else:
                        bad.append(("other command", " ".join(sg)[:120]))
        tot["calls"] += uses; tot["not kb"] += len(bad); tot["files"] += 1
        for k in kbs:
            if k.startswith("MISTYPED"):
                tot["mistyped kb paths (no such file)"] += 1
        if bad or len([k for k in kbs if not k.startswith("MISTYPED")]) != 1:
            print("%s: %d tool calls, kb=%s, model=%s" % (os.path.basename(p), uses, sorted(kbs), sorted(models)))
            for b in bad[:6]:
                print("    ", b)
        tot["model " + "/".join(sorted(models))] += 1
    print(dict(tot))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "acts":
        acts(int(sys.argv[2]) if len(sys.argv) > 2 else None)
    elif c == "quiz":
        quiz(int(sys.argv[2]))
    elif c == "cost":
        cost()
    elif c == "tier":
        tier()
    elif c == "transcripts":
        transcripts(sys.argv[2])
    else:
        print(__doc__)

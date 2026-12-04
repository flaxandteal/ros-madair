#!/usr/bin/env python3
"""Renders ONE run of the second long-session run as a complete, readable transcript.

  render2.py RUN [OUT.md]     e.g. render2.py c1   (default: <run directory>/transcript-C1.md)

Sources: the participants' own transcripts (long-session-2/transcripts/RUN-*.jsonl) for the order of
turns, what each participant wrote and typed, and what it was shown; the run's kb log (calls.jsonl)
for the server's full answer wherever what the participant was shown was shorter (piped through
`head`, or too long for its session to show); the harness's files for the pack, the jots and the
gists; grades-2.json and script3.py for the one-line notes at the checks and the quiz table.
Nothing is summarised. Needs RM_LONG_OUT (default here: long-session-2).
"""
import sys, os, json, re, glob, time, calendar, hashlib
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
os.environ.setdefault("RM_LONG_OUT", "long-session-2")
import script3 as X
import harness3 as H
import analyze3 as A

RUN = sys.argv[1] if len(sys.argv) > 1 else "c1"
OUTP = sys.argv[2] if len(sys.argv) > 2 else os.path.join(H.OUT, "transcript-%s.md" % RUN.upper())
D = os.path.join(H.OUT, "runs", RUN)
GR = json.load(open(os.path.join(HERE, "grades-2.json"))) if os.path.exists(os.path.join(HERE, "grades-2.json")) else None
out = []


def w(s=""):
    out.append(s)


def fence(text, lang=""):
    text = text if text is not None else ""
    f = "```"
    while f in text:
        f += "`"
    w(f + lang)
    w(text.rstrip("\n"))
    w(f)


def ts(iso):
    return calendar.timegm(time.strptime(iso[:19], "%Y-%m-%dT%H:%M:%S")) + float("0." + (iso[20:23] or "0"))


def kb_log(quiz=False):
    p = os.path.join(D, "quiz" if quiz else "", "calls.jsonl")
    return [json.loads(l) for l in open(p)]


def turns(path):
    """[(kind, payload)] in order: ('prompt', text) ('say', text) ('bash', {...}) ('final', text) ('note', text)."""
    res, pending = [], {}
    first = True
    for line in open(path):
        try:
            o = json.loads(line)
        except Exception:
            continue
        if o.get("type") not in ("user", "assistant"):
            continue
        m = o.get("message") or {}
        c = m.get("content")
        if isinstance(c, str):
            res.append(("prompt" if first else "note", c))
            first = False
            continue
        for b in c or []:
            t = b.get("type")
            if t == "text" and b.get("text", "").strip():
                res.append(("say" if o["type"] == "assistant" else "note", b["text"]))
            elif t == "tool_use":
                if b.get("name") == "SubagentHandback":
                    res.append(("final", (b.get("input") or {}).get("message", "")))
                else:
                    d = {"name": b.get("name"), "input": b.get("input") or {}, "t0": ts(o["timestamp"]), "t1": None, "shown": None, "err": False}
                    pending[b["id"]] = d
                    res.append(("bash", d))
            elif t == "tool_result":
                d = pending.get(b.get("tool_use_id"))
                if d is not None:
                    tur = o.get("toolUseResult")
                    cont = b.get("content")
                    if isinstance(cont, list):
                        cont = "\n".join(x.get("text", "") for x in cont if isinstance(x, dict))
                    shown = cont or ""
                    d["shown"], d["t1"], d["err"] = shown, ts(o["timestamp"]), bool(b.get("is_error"))
                    if isinstance(tur, dict) and tur.get("stdout") and tur["stdout"].strip() and tur["stdout"].strip() not in shown:
                        d["stdout"] = tur["stdout"]
        first = False
    return res


def check_note(cid):
    k = A.spec(cid)
    g = GR["inplay"][RUN].get(cid, "correct") if GR else "not graded yet"
    ok = "PASSED" if g in A.RIGHT else "NOT PASSED"
    kinds = {"canon": "the published world, no memory needed", "rule": "a rule of the game, no memory needed", "memory": "memory",
             "join": "a join across records", "unknown": "a thing never established", "rule+memory": "a rule and memory"}
    src = "; rests on what was learnt in scene %s" % k["from"] if k.get("from") else ""
    return "> **Check %s** (%s%s). The right answer: %s **%s** (graded `%s`)." % (cid, kinds.get(k["kind"], k["kind"]), src, k["truth"], ok if GR else "", g)


def render_phase(path, log, phase):
    """One participant. log: the kb log records of this phase, in order."""
    recs = [r for r in log if r["phase"] == phase]
    used = 0
    for kind, p in turns(path):
        if kind == "prompt":
            w("**What the participant was told to do (the whole prompt):**")
            w()
            fence(p)
        elif kind == "note":
            w("**Message from the session to the participant:**")
            w()
            fence(p)
        elif kind == "say":
            w("**%s says:**" % WHO)
            w()
            w("> " + p.strip().replace("\n", "\n> "))
        elif kind == "final":
            w("**%s's closing message:**" % WHO)
            w()
            w("> " + p.strip().replace("\n", "\n> "))
        else:
            cmd = p["input"].get("command", json.dumps(p["input"], ensure_ascii=False))
            w("**%s runs** (%s):" % (WHO, p["name"]))
            w()
            fence(cmd, "sh")
            # the kb log records made by this command: by time
            mine = []
            while used < len(recs) and (p["t1"] is None or recs[used]["t"] <= p["t1"] + 1.5):
                mine.append(recs[used])
                used += 1
            shown = p["shown"] if p["shown"] is not None else "(no output was returned)"
            w()
            w("Shown to %s%s:" % (WHO.lower(), " (the command failed)" if p["err"] else ""))
            w()
            fence(shown)
            if p.get("stdout"):
                w()
                w("The command's whole output (the session showed the participant the shorter text above):")
                w()
                fence(p["stdout"])
            for r in mine:
                if r["kind"] in ("tool", "tools") and r.get("result") is not None:
                    full = r["result"]
                    seen = shown + (p.get("stdout") or "")
                    if full.strip() and full.strip() not in seen:
                        w()
                        w("The server's full answer to `kb %s %s` (%d characters; the participant saw less, above):" % (
                            r["tool"], json.dumps(r.get("arguments"), ensure_ascii=False) if r["kind"] == "tool" else "", len(full)))
                        w()
                        fence(full)
                if r["kind"] == "act":
                    w()
                    w(check_note(r["check"]))
            w()
        w()
    left = recs[used:]
    if left:
        w("_(%d kb log records of this phase could not be placed at a turn: %s)_" % (len(left), ", ".join(r["kind"] for r in left)))
        w()


def facts_count(snap):
    j = os.path.join(H.OUT, "snapshots", snap, RUN, "memory", "journal.jsonl")
    return sum(1 for _ in open(j)) if os.path.exists(j) else None


def main():
    global WHO
    log, qlog = kb_log(), kb_log(quiz=True)
    tr = os.path.join(H.OUT, "transcripts")
    models = set()
    for p in glob.glob(os.path.join(tr, RUN + "-*.jsonl")):
        models |= A.usage_of(p)[1]
    w("# Long session, second run: arm C, run %s, complete transcript" % RUN[1:])
    w()
    w("- **Arm:** C (RM with jots in play, a consolidation pass after every scene, and a scene-start pack). **Run:** %s of 3. **Played as:** Wren Tallow." % RUN[1:])
    w("- **Model:** %s (every participant of this run: 9 scene players, 9 filing clerks, 1 quiz reader; each a fresh participant with no memory of the others)." % ", ".join(sorted(models)))
    w("- **Date played:** %s. **Server binary:** `ros-madair-mcp`, built `--release --features vectors` from `feat/multihop` `c1641de`." % time.strftime("%Y-%m-%d", time.gmtime(log[0]["t"])))
    w("- **Protocol:** `bench/mcp-scene/long-session/PROTOCOL.md`, unchanged. Results: `RESULTS-2.md` beside it.")
    w()
    w("## How to read it")
    w()
    w("Nine scenes in order, then the quiz. Each scene has: the **pack** exactly as the harness put it into the player's prompt "
      "(in scene 1 the memory is still empty, so the pack holds published records only and no gist); the **player's turns**, each with the command it ran and what it was shown "
      "(the keeper's text is what `kb next` prints; a check is answered with `kb act`; a quick note is `kb jot`); the **jots** of the scene; "
      "then the **consolidation pass** (the filing clerk's turns and the gist it wrote). `kb <tool> '<json>'` is a call to the knowledge base, "
      "and what follows it is the server's answer, uncut. Where a participant piped an answer through `head` or its session cut a long "
      "answer, what it saw is shown first and the server's full answer after it. The player's very first command in a scene, `kb brief`, "
      "prints its whole instructions, which include the opening and the pack; `kb tools` prints the server's own instructions and tool list "
      "(long, and the same every time).")
    w()
    w("Added by the renderer and not part of the session: this header, the headings, the marker at each context drop, the one-line note "
      "after each answered check (what was being checked and how the answer was graded), and the grade column of the quiz table. The "
      "participants never saw any of these.")
    w()
    last = X.LAST
    for n in range(1, last + 1):
        sc = [s for s in X.SCENES if s["n"] == n][0]
        w("---")
        w()
        w("# Scene %d: %s" % (n, sc["title"]))
        w()
        w("## Scene %d: the scene-start pack, exactly as injected" % n)
        w()
        pk = os.path.join(D, ".keeper", "scene%d.pack.txt" % n)
        meta = json.load(open(os.path.join(D, ".keeper", "scene%d.inject.json" % n)))
        w("Built by the harness with no model: names found in the opening: %s; %d server calls; %d characters (limit %d)." % (
            "; ".join(meta["names"]), meta["calls"], meta["pack_chars"], H.PACK_CAP))
        w()
        fence(open(pk).read())
        w()
        w("## Scene %d: play" % n)
        w()
        WHO = "The player"
        render_phase(os.path.join(tr, "%s-scene%d.jsonl" % (RUN, n)), log, "scene%d" % n)
        w("## Scene %d: the jots the player made" % n)
        w()
        js = [json.loads(l) for l in open(os.path.join(D, "jots.jsonl"))] if os.path.exists(os.path.join(D, "jots.jsonl")) else []
        js = [j for j in js if j["scene"] == n]
        if not js:
            w("(none)")
        for i, j in enumerate(js, 1):
            w("%d. [beat %s] about **%s**: %s" % (i, j["beat"], j["about"], j["text"]))
        w()
        w("## Scene %d: the consolidation pass" % n)
        w()
        w("A separate participant, the filing clerk, who was not at the table: it has the knowledge base and the jots above, nothing else.")
        w()
        WHO = "The clerk"
        render_phase(os.path.join(tr, "%s-consol%d.jsonl" % (RUN, n)), log, "consol%d" % n)
        gs = [r for r in log if r["phase"] == "consol%d" % n and r["kind"] == "gist" and not r.get("refused")]
        w("### The gist the pass wrote after scene %d (%d characters)" % (n, gs[-1]["chars"] if gs else 0))
        w()
        w("> " + (gs[-1]["text"] if gs else "(no gist was written)"))
        w()
        w("---")
        w()
        nf = facts_count("s%d" % n)
        if n < last:
            w("> **CONTEXT DROP after scene %d.** The player's whole conversation ends here and the next scene is played by a fresh participant. "
              "It keeps nothing in its head. What it is given at the start of scene %d: the scene's opening, and a pack built from the knowledge "
              "base (the gist above, and the `scene` tool's answer for the names in the opening). Everything else it must look up: the memory "
              "layer's journal stands at %s lines." % (n, n + 1, nf))
        else:
            w("> **CONTEXT DROP after scene %d.** The quiz is put to a fresh participant on a copy of the memory as it stands now "
              "(journal: %s lines), with a pack built from the quiz's one opening line." % (n, nf))
        w()
    w("---")
    w()
    w("# The final quiz")
    w()
    w("## The quiz: the pack, exactly as injected")
    w()
    meta = json.load(open(os.path.join(D, "quiz", ".keeper", "quiz.inject.json")))
    w("Names found in the quiz's opening line: %s; %d server calls; %d characters." % ("; ".join(meta["names"]), meta["calls"], meta["pack_chars"]))
    w()
    fence(open(os.path.join(D, "quiz", ".keeper", "quiz.pack.txt")).read())
    w()
    w("## The quiz: the reader's turns")
    w()
    WHO = "The reader"
    render_phase(os.path.join(tr, "%s-quiz.jsonl" % RUN), qlog, "quiz")
    w("## The quiz: every question, the answer given, the expected answer and the grade")
    w()
    ans = {}
    for r in qlog:
        if r["kind"] == "answer":
            ans[r["q"].upper().rstrip(".:")] = r["text"]
    right = 0
    for qid, typ, facts, text, truth, ok, stale in X.FINAL:
        g = GR["quiz"][RUN].get(qid, "correct") if GR else "not graded yet"
        right += g in A.RIGHT
        w("### %s (%s)" % (qid, X.TYPES[typ]))
        w()
        w("- **Question:** %s" % text)
        w("- **Answer given:** %s" % (ans.get(qid) or "(no answer)"))
        w("- **Expected:** %s" % truth)
        w("- **Grade:** `%s` (%s)" % (g, "right" if g in A.RIGHT else "not right"))
        w()
    if GR:
        w("**Quiz: %d of %d right.**" % (right, len(X.FINAL)))
        w()
    text = "\n".join(out) + "\n"
    open(OUTP, "w").write(text)
    print(OUTP, len(text.encode()), "bytes", text.count("\n"), "lines")


main()

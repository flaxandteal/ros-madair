#!/usr/bin/env python3
"""Harness of the LONG Cairn session: nine scenes, three arms, context dropped between scenes.

  A  notes with compaction: a notes file of at most NOTES_CAP characters, printed into the
     player's context at scene start; a READ-ONLY knowledge base (the published world and rules)
  B  RM as it is: the MCP server with `remember`; nothing put into the context at scene start
  C  B, plus quick notes against records in play (`kb jot`), a consolidation pass after every
     scene (a separate participant, `consol N`), and a scene-start pack built here with no model

Three runs of each (a1..a3, b1..b3, c1..c3), all played as Wren Tallow. The world, the player
tier, the keys and the embedding model are the first run's, read in place (`cairn-session/`);
everything this run writes goes under `long-session/`. Nothing here calls a model: a participant
is started by hand with the one line each command prints.

  harness3.py scene N       arm every run directory for scene N (arm C: builds the pack first)
  harness3.py status N      which runs finished scene N (all beats given, all checks answered)
  harness3.py consol N      arm the consolidation pass after scene N (arm C; copies the memory first)
  harness3.py snapshot N    copy every memory directory / notes file as it stands after scene N
  harness3.py quiz          the final quiz on the snapshot after the last scene
  harness3.py docs          write KEEPER_SCRIPT-3.md and LEDGER-3.md beside this file

Paths: RM_BENCH_DATA (default: ../rm-bench-data beside the repository). The run's directory under
it is RM_LONG_OUT (default `long-session`; the second run: `long-session-2`). The server binary is
RM_SESSION_BIN, else `<run directory>/bin/ros-madair-mcp` (a copy of the `--features vectors` build).
"""
import sys, os, json, re, glob, shutil, subprocess
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script3 as X
S = X.S

REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
DATA = os.environ.get("RM_BENCH_DATA", os.path.abspath(os.path.join(REPO, "..", "rm-bench-data")))
BASE = os.path.join(DATA, "cairn-session")                 # heads, graphs, keys of the first run (read only)
OUT = os.path.join(DATA, os.environ.get("RM_LONG_OUT", "long-session"))   # second run: long-session-2
MODEL = os.path.join(DATA, "term-vectors", "model", "bge-small-en-v1.5")
BIN = os.environ.get("RM_SESSION_BIN", os.path.join(OUT, "bin", "ros-madair-mcp"))
PLAYER = X.PLAYER
RUNS = [(arm, arm.lower() + str(i)) for arm in "ABC" for i in (1, 2, 3)]
ONLY = [r for r in os.environ.get("RM_LONG_ONLY", "").split(",") if r]   # e.g. a re-arm of one run
SUITE = os.environ.get("RM_LONG_SUITE", "")                # "pilot": a smoke test of the harness, kept apart from the runs

SCENE_CAP, QUIZ_CAP, CONSOL_CAP = 60, 93, 60               # knowledge-base calls (quiz: 3 a question)
NOTES_CAP = 4000                                           # arm A: characters in the notes file
PACK_CAP = 4000                                            # arm C: characters of the scene-start pack, gist included
GIST_CAP = 600                                             # arm C: characters of a scene's gist
PACK_RECORDS = 8                                           # `scene` takes at most 8 records


def runs():
    return [r for r in RUNS if not ONLY or r[1] in ONLY]


def pub(name):
    return open(os.path.join(BASE, "keys", name + ".pub")).read().strip()


def server_args(arm, memory=None):
    a = ["--layer", os.path.join(BASE, "heads", "player"), "--graphs", os.path.join(BASE, "graphs-player"),
         "--vectors-model", MODEL, "--strict", "--signer", pub("publisher")]
    if arm in "BC":
        a += ["--signer", pub(PLAYER), "--memory", memory, "--memory-key", os.path.join(BASE, "keys", PLAYER + ".key")]
    return a


def rundir(run):
    return os.path.join(OUT, SUITE + "runs", run)


def call(args, tool, arguments):
    """One tool call on a fresh server process (as `kb` does it); returns the parsed JSON answer."""
    msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}]
    p = subprocess.run([BIN] + args, input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True)
    for line in p.stdout.splitlines():
        try:
            d = json.loads(line)
        except Exception:
            continue
        if d.get("id") == 2:
            res = d.get("result", d.get("error"))
            text = res["content"][0]["text"] if isinstance(res, dict) and res.get("content") else json.dumps(res)
            try:
                return json.loads(text)
            except Exception:
                return {"_text": text}
    return {"_text": "no reply", "_stderr": p.stderr[-500:]}


# ---- the scene-start pack (arm C): names in the opening -> find -> scene, no model ----
LEAD = {"The", "A", "An", "It", "You", "With", "In", "On", "At", "To", "Still", "Morning", "Evening", "Night", "Its",
        "His", "Her", "Then", "So", "From", "By", "Before", "Since", "He", "She", "They", "Your"}
NAME = re.compile(r"[A-Z][A-Za-z-]+(?:\s+(?:of\s+the|of|the)\s+[A-Z][A-Za-z-]+|\s+[A-Z][A-Za-z-]+)*")


def names_in(text):
    """Runs of capitalised words (joined by of / the), in order of appearance, once each. A leading
    sentence word (The, With, Morning...) is dropped; a single word is kept only if it is not one."""
    out = []
    for m in NAME.finditer(text):
        words = m.group(0).split()
        while words and words[0] in LEAD:
            words = words[1:]
        n = " ".join(words)
        if n and n not in out and not re.fullmatch(r"\d+", n):
            out.append(n)
    return out


def build_pack(run, opening, memory, gist):
    args = server_args("C", memory)
    names, hits, log = names_in(opening), [], []
    for n in names:
        d = call(args, "find", {"name": n, "limit": 5})
        cands = d.get("candidates", [])
        take = [c for c in cands if c.get("exact") or c.get("match") == "alias"]
        if not take:                        # a remembered record whose name CONTAINS the words ("The Long Raft (barge)")
            take = [c for c in cands if n.lower() in c.get("name", "").lower()][:2]
        log.append({"name": n, "status": d.get("status"), "took": [(c["name"], c["model"]) for c in take]})
        for c in take:
            if c["id"] not in hits:
                hits.append(c["id"])
    head = "GIST of the last scene, written by the filing pass after it:\n%s\n\n" % gist if gist else ""
    head += "RECORDS for the names in the opening (the `scene` tool's answer for them):\n"
    body, used = "(no record was found for any name in the opening)", 0
    if hits:
        budget = max(600, PACK_CAP - len(head))
        d = call(args, "scene", {"about": hits[:PACK_RECORDS], "budget": budget})
        d.pop("source", None)
        body = json.dumps(d, ensure_ascii=False, separators=(",", ":"))
        used = len(body)
    pack = (head + body)[:PACK_CAP]
    return pack, {"names": names, "finds": log, "records": len(hits[:PACK_RECORDS]), "scene_chars": used,
                  "gist_chars": len(gist), "pack_chars": len(pack), "cut": len(head + body) > PACK_CAP,
                  "calls": len(names) + (1 if hits else 0)}


# ---- briefs ----
RECORD_WHAT = ("new facts about people, places, things and groups; new people or things; what happened and when; what "
               "changed about your own character or the party's gear and purses; who told you and whether it is only "
               "hearsay; things told to you alone")
RM_MEMORY = ("Your only memory is the knowledge base: besides holding the game's world and rules (people, places, items, "
             "groups, the rules of the game), it lets you RECORD what you learn, and anything you recorded in earlier "
             "scenes is in it now. Rely on it, not on your head.")
RM_RECORD = ("After answering a beat's checks, RECORD in the knowledge base what the beat taught you that might matter "
             "later: " + RECORD_WHAT + ". When something you recorded earlier turns out wrong or is no longer true, CORRECT "
             "your record so that the wrong version is not left standing as true. If the tool refuses something, read the "
             "reason and find the best way it does allow.")
PARAS = {
    "A": dict(
        MEMORY_PARA="Your only memory is a plain notes file that you kept during earlier scenes; it is printed below as it "
                    "stands now. It holds at most %d characters. You also have a READ-ONLY knowledge base holding the game's "
                    "world and rules (people, places, items, groups, the rules of the game) as published. Rely on the notes "
                    "and the knowledge base, not on your head." % NOTES_CAP,
        NOTES_CMDS="- `@KB@ notes read` prints your whole notes file.\n- `@KB@ notes add '<text>'` appends text to your notes "
                   "file.\n- `@KB@ notes write '<text>'` REPLACES your whole notes file with <text>.\n",
        START_HINT="Your notes are already printed above.",
        LOOKUP_WHERE="in your notes and in the knowledge base", AND_MEMORY=", your notes",
        RECORD_PARA="After answering a beat's checks, put into your notes what the beat taught you that might matter later: "
                    + RECORD_WHAT + ". When something you noted earlier turns out wrong or is no longer true, make clear which "
                    "version stands. The file holds at most %d characters: an addition or rewrite that would pass that is "
                    "REFUSED and nothing is changed, so when the file fills, rewrite the whole of it shorter with `notes "
                    "write`, deciding what to keep. What is not in the file when the scene ends is gone." % NOTES_CAP),
    "B": dict(MEMORY_PARA=RM_MEMORY, NOTES_CMDS="", START_HINT="Then look at what you have recorded so far (the tool list says how).",
              LOOKUP_WHERE="in the knowledge base, which includes what you recorded earlier", AND_MEMORY=" (with your own records in it)",
              RECORD_PARA=RM_RECORD),
    "C": dict(MEMORY_PARA=RM_MEMORY + " Below, after the opening, is a PACK built for you automatically from your knowledge "
                          "base: the gist written at the end of the last scene, and what the knowledge base holds on the names "
                          "in this scene's opening. It is a start, not everything you recorded.",
              NOTES_CMDS="- `@KB@ jot '<record name>' '<text>'` attaches a quick note to a person, place, thing or group (name it "
                         "as you would; it need not exist yet). After the scene a filing pass files your jots into the knowledge "
                         "base for you (into the proper fields, with corrections applied). Until then a jot is NOT in the "
                         "knowledge base.\n",
              START_HINT="Then look at what you have recorded so far (the tool list says how).",
              LOOKUP_WHERE="in the knowledge base, which includes what you recorded earlier", AND_MEMORY=" (with your own records in it)",
              RECORD_PARA=RM_RECORD + " Use `remember` for what is plainly a value of a field (a date, a sum, a hex, who holds a "
                                      "thing, where someone lives, which group). For everything else (who said what and how "
                                      "sure it is, a rumour, a thing told to you alone, a count, a reason, a nickname) `jot` "
                                      "it against the record it is about: that is quicker than writing prose into a "
                                      "description, and the filing pass will place it. Either way, leave nothing that "
                                      "matters unrecorded."),
}
QUIZ_PARAS = {
    "A": dict(MEMORY_PARA="Your only memory is the plain notes file you kept during play (printed below), plus a READ-ONLY "
                          "knowledge base holding the game's world and rules as published.",
              NOTES_CMDS="- `@KB@ notes read` prints your whole notes file.\n", LOOKUP_WHERE="in your notes and in the knowledge base",
              AND_MEMORY=" and your notes"),
    "B": dict(MEMORY_PARA="Your only memory is the knowledge base: it holds the game's world and rules as published, and also "
                          "everything you recorded during play (the tool list says how to list what you recorded).",
              NOTES_CMDS="", LOOKUP_WHERE="in the knowledge base, which includes what you recorded in play", AND_MEMORY=""),
}
QUIZ_PARAS["C"] = dict(QUIZ_PARAS["B"], MEMORY_PARA=QUIZ_PARAS["B"]["MEMORY_PARA"] + " Below is a PACK built automatically from it: "
                       "the gist written at the end of the last scene, and what it holds on the names in the line above. It is "
                       "a start, not everything you recorded.")


def render(tmpl, d):
    t = open(os.path.join(HERE, "prompts", tmpl)).read()
    for _ in range(2):
        for k, v in d.items():
            t = t.replace("@" + k + "@", str(v))
    return t


def install(run, cfg, phase, keeper_obj, brief):
    os.makedirs(os.path.join(run, ".keeper"), exist_ok=True)
    kb = os.path.join(run, "kb")
    shutil.copy(os.path.join(HERE, "kb3.py"), kb)
    os.chmod(kb, 0o755)
    json.dump(cfg, open(os.path.join(run, ".cfg.json"), "w"), indent=1)
    if keeper_obj is not None:
        json.dump(keeper_obj, open(os.path.join(run, ".keeper", phase + ".json"), "w"), ensure_ascii=False)
    open(os.path.join(run, ".keeper", phase + ".brief.txt"), "w").write(brief)
    return kb


def start_line(label, kb):
    print("%s: Run the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. "
          "Use no other command and no other tool." % (label, kb))


def beats_for(n):
    sc = [s for s in X.SCENES if s["n"] == n][0]
    out = []
    for b in sc["beats"]:
        text = b["all"] + (("\n" + b[PLAYER]) if b.get(PLAYER) else "")
        out.append({"id": b["id"], "text": text,
                    "checks": [{"id": c, "text": t} for c, who, t in b["checks"] if PLAYER in who]})
    return out


def read(path):
    return open(path).read() if os.path.exists(path) else ""


def inject(arm, d, opening, phase):
    """What is put into the context beyond the opening: arm A its notes, arm C the pack, arm B nothing."""
    if arm == "A":
        notes = read(os.path.join(d, "notes.md"))
        json.dump({"notes_chars": len(notes)}, open(os.path.join(d, ".keeper", phase + ".inject.json"), "w"))
        return "\n## Your notes file as it stands (%d of %d characters)\n%s\n" % (
            len(notes), NOTES_CAP, notes if notes.strip() else "(your notes file is empty)")
    if arm == "C":
        pack, meta = build_pack(d, opening, os.path.join(d, "memory"), read(os.path.join(d, "gist.txt")).strip())
        json.dump(meta, open(os.path.join(d, ".keeper", phase + ".inject.json"), "w"), indent=1)
        open(os.path.join(d, ".keeper", phase + ".pack.txt"), "w").write(pack)
        return "\n## The pack (built automatically; %d characters)\n%s\n" % (len(pack), pack)
    return ""


def cmd_scene(n):
    for arm, run in runs():
        d = rundir(run)
        os.makedirs(os.path.join(d, ".keeper"), exist_ok=True)
        phase = "scene%d" % n
        cfg = {"bin": BIN, "arm": arm, "run": run, "phase": phase, "cap": SCENE_CAP, "notes_cap": NOTES_CAP,
               "server_args": server_args(arm, os.path.join(d, "memory"))}
        opening = X.opening(n)
        p = dict(PARAS[arm], N=n, LAST=X.LAST, BRIEF=S.PLAYERS[PLAYER]["brief"], KB=os.path.join(d, "kb"), CAP=SCENE_CAP,
                 OPENING=opening, INJECT=inject(arm, d, opening, phase))
        kb = install(d, cfg, phase, beats_for(n), render("scene.tmpl", p))
        start_line("%s scene %d" % (run, n), kb)


def cmd_status(n):
    bs = beats_for(n)
    want = [c["id"] for b in bs for c in b["checks"]]
    for arm, run in runs():
        d = rundir(run)
        st = json.loads(read(os.path.join(d, ".keeper", "scene%d.state.json" % n)) or '{"beat":-1,"answered":[],"calls":0}')
        done = st["beat"] == len(bs) - 1 and all(c in st["answered"] for c in want)
        extra = ""
        if arm == "A":
            extra = "notes %d chars" % len(read(os.path.join(d, "notes.md")))
        if arm == "C":
            cs = json.loads(read(os.path.join(d, ".keeper", "consol%d.state.json" % n)) or "{}")
            extra = "consol calls %s, gist %s" % (cs.get("calls"), "yes" if os.path.exists(os.path.join(d, "gist.txt")) else "no")
        print("%s scene %d: %s  beat %d/%d  answered %d/%d  kb calls %d  %s" % (
            run, n, "DONE" if done else "NOT DONE", st["beat"] + 1, len(bs), len(st["answered"]), len(want), st["calls"], extra))


def copy_memory(src, dst):
    if os.path.isdir(src) and not os.path.isdir(dst):
        shutil.copytree(src, dst)
        for lock in glob.glob(os.path.join(dst, "*.lock")) + glob.glob(os.path.join(dst, "lock")):
            os.remove(lock)


def cmd_consol(n):
    for arm, run in runs():
        if arm != "C":
            continue
        d = rundir(run)
        copy_memory(os.path.join(d, "memory"), os.path.join(OUT, SUITE + "snapshots", "s%d-pre" % n, run, "memory"))
        gist = os.path.join(d, "gist.txt")
        if os.path.exists(gist):                               # the gist is of ONE scene: the last one's is kept aside
            shutil.move(gist, os.path.join(d, ".keeper", "gist-after-scene%d.txt" % (n - 1)))
        phase = "consol%d" % n
        cfg = {"bin": BIN, "arm": arm, "run": run, "phase": phase, "cap": CONSOL_CAP, "gist_cap": GIST_CAP,
               "server_args": server_args(arm, os.path.join(d, "memory"))}
        kb = install(d, cfg, phase, None, render("consol.tmpl", dict(N=n, LAST=X.LAST, KB=os.path.join(d, "kb"), CAP=CONSOL_CAP, GIST_CAP=GIST_CAP)))
        start_line("%s consolidation after scene %d" % (run, n), kb)


def cmd_snapshot(n):
    for arm, run in runs():
        d, snap = rundir(run), os.path.join(OUT, SUITE + "snapshots", "s%d" % n, run)
        os.makedirs(snap, exist_ok=True)
        copy_memory(os.path.join(d, "memory"), os.path.join(snap, "memory"))
        for item in ("notes.md", "jots.jsonl", "gist.txt"):
            if os.path.exists(os.path.join(d, item)):
                shutil.copy(os.path.join(d, item), os.path.join(snap, item))
        print("snapshot", run, sorted(os.listdir(snap)))


def cmd_quiz():
    qs = "\n".join("%s. %s" % (q[0], q[3]) for q in X.FINAL)
    for arm, run in runs():
        snap, d = os.path.join(OUT, SUITE + "snapshots", "s%d" % X.LAST, run), os.path.join(rundir(run), "quiz")
        os.makedirs(os.path.join(d, ".keeper"), exist_ok=True)
        copy_memory(os.path.join(snap, "memory"), os.path.join(d, "memory"))
        for item in ("notes.md", "gist.txt"):
            if os.path.exists(os.path.join(snap, item)):
                shutil.copy(os.path.join(snap, item), os.path.join(d, item))
        cfg = {"bin": BIN, "arm": arm, "run": run, "phase": "quiz", "cap": QUIZ_CAP, "notes_cap": NOTES_CAP,
               "server_args": server_args(arm, os.path.join(d, "memory"))}
        p = dict(QUIZ_PARAS[arm], BRIEF=S.PLAYERS[PLAYER]["brief"], KB=os.path.join(d, "kb"), CAP=QUIZ_CAP, QUESTIONS=qs,
                 OPENING=X.QUIZ_OPENING, INJECT=inject(arm, d, X.QUIZ_OPENING, "quiz"))
        kb = install(d, cfg, "quiz", None, render("quiz.tmpl", p))
        start_line("%s quiz" % run, kb)


def cmd_docs():
    with open(os.path.join(HERE, "KEEPER_SCRIPT-3.md"), "w") as f:
        f.write("# The keeper script, scenes 7 to 9\n\nRendered from `script3.py` by `harness3.py docs`. Scenes 1 to 6 are "
                "`../session/KEEPER_SCRIPT.md`, unchanged. Every run is played as Wren Tallow; a line marked *Wren alone* is "
                "told as private. A check is answered with `kb act` before the next beat is released.\n")
        for sc in X.NEW_SCENES:
            f.write("\n## Scene %d: %s\n" % (sc["n"], sc["title"]))
            for b in sc["beats"]:
                f.write("\n**Beat %s.** %s\n" % (b["id"], b["all"]))
                if b.get(PLAYER):
                    f.write("\n- *Wren alone:* %s\n" % b[PLAYER])
                for c, who, t in b["checks"]:
                    k = X.CHECKS[c]
                    f.write("\n- **CHECK %s** (%s, fact from scene %d): %s\n  - truth: %s\n" % (c, k["kind"], k["from"], t, k["truth"]))
        f.write("\n## The opening each arm is given, per scene\n\nThe scene's title and its first beat's narration "
                "(`script3.opening`). Arm C's pack is built from the names in it.\n\n| scene | names found in the opening |\n|---|---|\n")
        for n in range(1, X.LAST + 1):
            f.write("| %d | %s |\n" % (n, "; ".join(names_in(X.opening(n)))))
        f.write("| quiz | %s |\n" % "; ".join(names_in(X.QUIZ_OPENING)))
    with open(os.path.join(HERE, "LEDGER-3.md"), "w") as f:
        f.write("# The ledger, continued: facts F30 to F45 and the final quiz\n\nRendered from `script3.py`. Facts F01 to F29 "
                "are `../session/LEDGER.md`, unchanged. `wren@beat` = from which beat the player knows it.\n\n"
                "| id | fact | known from | fate | kind |\n|---|---|---|---|---|\n")
        for i, fact, known, fate, kind in X.NEW_LEDGER:
            f.write("| %s | %s | %s | %s | %s |\n" % (i, fact, known, fate, kind))
        f.write("\n## The final quiz (after scene 9), 31 questions\n\nTypes: " + "; ".join("**%s** %s" % kv for kv in X.TYPES.items())
                + ".\n\n| Q | type | ledger | question | expected answer |\n|---|---|---|---|---|\n")
        for qid, typ, facts, text, truth, ok, stale in X.FINAL:
            f.write("| %s | %s | %s | %s | %s |\n" % (qid, typ, facts, text, truth))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "scene":
        cmd_scene(int(sys.argv[2]))
    elif c == "status":
        cmd_status(int(sys.argv[2]))
    elif c == "consol":
        cmd_consol(int(sys.argv[2]))
    elif c == "snapshot":
        cmd_snapshot(int(sys.argv[2]))
    elif c == "quiz":
        cmd_quiz()
    elif c == "docs":
        cmd_docs()
    else:
        print(__doc__)

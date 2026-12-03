#!/usr/bin/env python3
"""Harness of the intelligibility probe: can a fresh agent read memory that OTHER agents stored
in their own way? Nothing here calls a model; it prepares what a reader may touch.

It reuses the Cairn session test (`bench/mcp-scene/session/`): its questions (`script.py` quiz 3,
`script2.py` quiz X), its `kb.py` wrapper (copied into each run directory, with `remember`
refused), its server binary, base head, keys and call budget. The nine memory layers of the two
runs are read from COPIES under `memory-probes/intelligibility/layers/`; neither run's data is
written to.

  probe.py layers          copy the nine layers (snapshot after scene 6) into the probe's data directory
  probe.py cells           list every cell (part, layers, mode, model, question set)
  probe.py arm [PART]      make the run directories; print the line each reader is started with
  probe.py docs            write QUESTIONS.md beside this file

A cell is one reader: a part, a set of layers, a question set (quiz3 | quizx | quizb), a model.
Two server modes:
  memory   base + ONE layer opened with --memory, as its owner's quizzes were (part 1a only)
  layers   base + one or three layers, each given as a plain read-only --layer (everything else)
"""
import sys, os, json, glob, shutil
HERE = os.path.dirname(os.path.abspath(__file__))
SESSION = os.path.abspath(os.path.join(HERE, "..", "..", "mcp-scene", "session"))
sys.path.insert(0, HERE)
sys.path.insert(0, SESSION)
import script as S, script2 as X, harness as H
import questions as Q

OUT = os.path.join(H.DATA, "memory-probes", "intelligibility")
BASE = H.OUT                                                     # cairn-session: heads, graphs, keys (read only)
RUN2 = os.path.join(H.DATA, "cairn-session-2")
BIN = os.environ.get("RM_SESSION_BIN", os.path.join(RUN2, "bin", "ros-madair-mcp"))
LAYERS = os.path.join(OUT, "layers")
CAP = H.QUIZ_CAP                                                 # 60, as the earlier quizzes
PLAYERS = ("wren", "corvin", "isolde")
STYLES = ("run1", "fields", "cap")
SNAP = {"run1": lambda p: os.path.join(BASE, "runs-snapshots", "s6", "rm-" + p, "memory"),
        "fields": lambda p: os.path.join(RUN2, "runs-snapshots", "s6", "fields-" + p, "memory"),
        "cap": lambda p: os.path.join(RUN2, "runs-snapshots", "s6", "cap-" + p, "memory")}
MEMORY_EXTRA = {"run1": ["--memory-fields", "off"], "fields": [], "cap": ["--memory-text-cap", "10"]}   # as harness2.EXTRA

SINGLE = ["run1-wren", "fields-corvin", "cap-isolde"]            # part 1: one layer of each style
# Stacks, listed bottom to top (the base head is below them all; the LAST layer is on top).
STACKS = {
    "run1": ["run1-wren", "run1-corvin", "run1-isolde"],
    "fields": ["fields-wren", "fields-corvin", "fields-isolde"],
    "cap": ["cap-wren", "cap-corvin", "cap-isolde"],
    "rotA": ["run1-wren", "fields-corvin", "cap-isolde"],        # capped layer on top
    "rotB": ["cap-wren", "run1-corvin", "fields-isolde"],        # fields layer on top
    "rotC": ["fields-wren", "cap-corvin", "run1-isolde"],        # first-run layer on top
}
OTHER_MODEL = os.environ.get("RM_PROBE_OTHER_MODEL", "haiku")
KINDS_PARA = ("- You may start from KINDS of record instead of only from names. `overview` lists the kinds (models) "
              "with their ontology (CIDOC) classes. You can list every record of a kind with `query`, for example "
              "every Event, every NPC, every PC, every Relic, every Place, every Group, every Document "
              "(`{\"model\": \"Event\", \"limit\": 100}`), and then read them with `scene` or `get`.\n")


def cells():
    """(cell id, part, layers bottom-to-top, mode, model, question set, kinds hint)"""
    out = []
    for l in SINGLE:
        out.append(("p1a-%s-quiz3" % l, "1a", [l], "memory", "sonnet", "quiz3", False))
    for l in SINGLE:
        for qs in ("quiz3", "quizx"):
            out.append(("p1b-%s-%s" % (l, qs), "1b", [l], "layers", "sonnet", qs, False))
    for arm in STYLES:
        for qs in ("quiz3", "quizx", "quizb"):
            out.append(("p2-%s-%s" % (arm, qs), "2", STACKS[arm], "layers", "sonnet", qs, False))
    for rot in ("rotA", "rotB", "rotC"):
        for qs in ("quiz3", "quizx", "quizb"):
            out.append(("p3-%s-%s" % (rot, qs), "3", STACKS[rot], "layers", "sonnet", qs, False))
    # Added after the first reader of p3-rotA-quizx declared its own run void (it used python3 and a scratch
    # file, and gave NO answers). The void run is kept and reported; this is a second reader of the same cell.
    out.append(("p3-rotA-quizx-r2", "3", STACKS["rotA"], "layers", "sonnet", "quizx", False))
    for qs in ("quiz3", "quizx", "quizb"):
        out.append(("p3m-rotA-%s" % qs, "3m", STACKS["rotA"], "layers", OTHER_MODEL, qs, False))
    for qs in ("quiz3", "quizx", "quizb"):
        out.append(("p5-rotA-%s" % qs, "5", STACKS["rotA"], "layers", "sonnet", qs, True))
    return out


def pub(name):
    return open(os.path.join(BASE, "keys", name + ".pub")).read().strip()


def gen(layer):
    d = os.path.join(LAYERS, layer)
    return os.path.join(d, open(os.path.join(d, "current")).read().strip())


def server_args(layers, mode, run):
    a = ["--layer", os.path.join(BASE, "heads", "player")]
    if mode == "layers":
        for l in layers:
            a += ["--layer", gen(l)]
    a += ["--graphs", os.path.join(BASE, "graphs-player"), "--vectors-model", H.MODEL, "--strict", "--signer", pub("publisher")]
    for p in sorted({l.split("-")[1] for l in layers}, key=PLAYERS.index):
        a += ["--signer", pub(p)]
    if mode == "memory":
        style, player = layers[0].split("-")
        mem = os.path.join(run, "memory")                         # the --memory server writes locks: a copy per run
        if not os.path.isdir(mem):
            shutil.copytree(os.path.join(LAYERS, layers[0]), mem)
        a += ["--memory", mem, "--memory-key", os.path.join(BASE, "keys", player + ".key")] + MEMORY_EXTRA[style]
    return a


def questions(qs, single_owner=None):
    """[(id, text, truth)] of a question set, reworded for a reader."""
    def reword(qid, text):
        if qid in Q.REWORD:
            text = Q.REWORD[qid][0 if single_owner else 1]
        return text.replace("@OWNER@", S.PLAYERS[single_owner]["name"] if single_owner else "")
    if qs == "quiz3":
        out = []
        for qid, text, truth, kind in S.QUIZ[3]:
            if isinstance(truth, dict):
                truth = truth[single_owner] if single_owner else Q.Q7_STACK_TRUTH
            out.append((qid, reword(qid, text), truth))
        return out
    if qs == "quizx":
        return [(q[0], reword(q[0], q[2]), q[3]) for q in X.XQUIZ]
    return [(b[0], b[2], b[3]) for b in Q.BREAK]


KB_BRIEF = ("def main():\n    a = sys.argv[1:]\n",
            "def main():\n    a = sys.argv[1:]\n    if a[:1] == ['brief']:\n        print(open(os.path.join(RUN, '.keeper', CFG['phase'] + '.brief.txt')).read())\n        log({'kind': 'brief'})\n        return\n")
# A reader may not write: `remember` is refused by the wrapper unless it only lists (memory mode;
# in layers mode the server has no such tool at all).
KB_GUARD = ("        s = load_state()\n        if s[\"calls\"] >= CFG[\"cap\"]:",
            "        if tool == 'remember' and not (isinstance(args, dict) and args.get('list') and not args.get('facts') and not args.get('forget')):\n"
            "            print('This knowledge base is read-only for you: nothing can be recorded or changed.')\n"
            "            log({'kind': 'refused-write', 'tool': tool, 'arguments': args})\n"
            "            sys.exit(1)\n"
            "        s = load_state()\n        if s[\"calls\"] >= CFG[\"cap\"]:")


def install(run, cfg, brief):
    os.makedirs(os.path.join(run, ".keeper"), exist_ok=True)
    src = open(os.path.join(SESSION, "kb.py")).read()
    for old, new in (KB_BRIEF, KB_GUARD):
        assert old in src, "kb.py changed: " + old
        src = src.replace(old, new)
    kb = os.path.join(run, "kb")
    open(kb, "w").write(src)
    os.chmod(kb, 0o755)
    json.dump(cfg, open(os.path.join(run, ".cfg.json"), "w"), indent=1)
    open(os.path.join(run, ".keeper", cfg["phase"] + ".brief.txt"), "w").write(brief)
    return kb


def brief(run, layers, mode, qs, kinds):
    single = layers[0].split("-")[1] if len(layers) == 1 else None
    if single:
        who = "your companion " + S.PLAYERS[single]["name"]
        para = ("Your only source is the knowledge base: it holds the game's world and rules as published, and also "
                "what %s recorded during play%s." % (who, " (the tool list says how to list what was recorded)" if mode == "memory" else ""))
    else:
        who = "your companions"
        para = ("Your only source is the knowledge base: it holds the game's world and rules as published, and also "
                "what your three companions each recorded during play.")
    t = open(os.path.join(HERE, "prompts", "reader.tmpl")).read()
    qtext = "\n".join("%s. %s" % (i, text) for i, text, _ in questions(qs, single))
    d = {"MEMORY_PARA": para, "WHOSE": who, "KB": os.path.join(run, "kb"), "CAP": CAP, "QUESTIONS": qtext,
         "EXAMPLE": {"quiz3": "Q3", "quizx": "X3", "quizb": "B3"}[qs], "KINDS_PARA": KINDS_PARA if kinds else ""}
    for _ in range(2):
        for k, v in d.items():
            t = t.replace("@" + k + "@", str(v))
    return t


def cmd_layers():
    for style in STYLES:
        for p in PLAYERS:
            dst = os.path.join(LAYERS, "%s-%s" % (style, p))
            if not os.path.isdir(dst):
                shutil.copytree(SNAP[style](p), dst)
                for lock in glob.glob(os.path.join(dst, "*.lock")):
                    os.remove(lock)
            print(dst, open(os.path.join(dst, "current")).read().strip())


def cmd_arm(part=None):
    for cid, p, layers, mode, model, qs, kinds in cells():
        if part and p != part:
            continue
        run = os.path.join(OUT, "runs", cid)
        if os.path.exists(os.path.join(run, "calls.jsonl")):
            print("# %s: already run, left alone" % cid)
            continue
        os.makedirs(run, exist_ok=True)
        cfg = {"bin": BIN, "arm": "p" + p, "player": "reader", "phase": qs, "cap": CAP, "cell": cid, "layers": layers,
               "mode": mode, "model": model, "kinds": kinds, "server_args": server_args(layers, mode, run)}
        kb = install(run, cfg, brief(run, layers, mode, qs, kinds))
        print("%s\t%s\tRun the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. "
              "Use no other command and no other tool." % (cid, model, kb))


def cmd_docs():
    with open(os.path.join(HERE, "QUESTIONS.md"), "w") as f:
        f.write("# Intelligibility probe: questions and answers\n\nRendered from `questions.py` (and from `script.py` quiz 3 "
                "and `script2.py` quiz X of the Cairn session test) by `probe.py docs`. Written and committed before any "
                "reader ran.\n\n## Breakage questions (set `quizb`)\n")
        for i, kind, text, truth, right in Q.BREAK:
            f.write("\n### %s (%s)\n\n- **Asked:** %s\n- **Answer:** %s\n- **Graded:** %s\n" % (i, kind, text, truth, right))
        for qs, title in (("quiz3", "Quiz 3 as put to a reader of a stack (set `quiz3`)"), ("quizx", "Quiz X as put to a reader (set `quizx`)")):
            f.write("\n## %s\n\n| Q | asked | answer |\n|---|---|---|\n" % title)
            for i, text, truth in questions(qs):
                f.write("| %s | %s%s | %s |\n" % (i, text, " *(reworded)*" if i in Q.REWORD else "", truth))
        f.write("\nFor a reader of ONE layer, quiz 3's Q7 asks for the purse of that layer's owner (answer: Wren 2, Corvin 4, "
                "Isolde 13), as the owner's own quiz did.\n")


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "layers":
        cmd_layers()
    elif c == "cells":
        for cid, p, layers, mode, model, qs, kinds in cells():
            print("%-28s part %-2s %-6s %-6s %s%s" % (cid, p, mode, model, " + ".join(layers), "  [kinds hint]" if kinds else ""))
    elif c == "arm":
        cmd_arm(sys.argv[2] if len(sys.argv) > 2 else None)
    elif c == "docs":
        cmd_docs()
    else:
        print(__doc__)

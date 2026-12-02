#!/usr/bin/env python3
"""Harness of the Cairn session test. Nothing here calls a model; it prepares what a participant
may touch and collects what they left.

  harness.py init                 make the run directories (outside the repo), render the docs
  harness.py scene N              arm every run directory for scene N (cfg, keeper beats, brief)
  harness.py snapshot N           copy every memory directory / notes file as it stands after scene N
  harness.py quiz K [arm-player]  make quiz K's run directories on the snapshot after scene 2K
  harness.py docs                 write KEEPER_SCRIPT.md and LEDGER.md beside this file

A participant is then started with the one line `harness.py scene` / `quiz` prints: "run
<dir>/kb brief and follow it".
"""
import sys, os, json, shutil, glob
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script as S

REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
DATA = os.environ.get("RM_BENCH_DATA", os.path.abspath(os.path.join(REPO, "..", "rm-bench-data")))
OUT = os.path.join(DATA, "cairn-session")
MODEL = os.path.join(DATA, "term-vectors", "model", "bge-small-en-v1.5")
BIN = os.path.join(REPO, "target", "release", "ros-madair-mcp")
SUITE = os.environ.get("RM_SESSION_SUITE", "runs")       # a second model's run goes in another suite
RUNS = os.path.join(OUT, SUITE)
ARMS = [("rm", "wren"), ("rm", "corvin"), ("rm", "isolde"), ("nomem", "wren"), ("notes", "wren")]
SCENE_CAP, QUIZ_CAP = 60, 60


def pub(name):
    return open(os.path.join(OUT, "keys", name + ".pub")).read().strip()


def server_args(arm, player, memory=None):
    a = ["--layer", os.path.join(OUT, "heads", "player"), "--graphs", os.path.join(OUT, "graphs-player"),
         "--vectors-model", MODEL, "--strict", "--signer", pub("publisher")]
    if arm == "rm":
        a += ["--signer", pub(player), "--memory", memory, "--memory-key", os.path.join(OUT, "keys", player + ".key")]
    return a


def rundir(arm, player):
    return os.path.join(RUNS, arm + "-" + player)


def beats_for(n, player):
    sc = [s for s in S.SCENES if s["n"] == n][0]
    out = []
    for b in sc["beats"]:
        text = b["all"] + (("\n" + b[player]) if b.get(player) else "")
        out.append({"id": b["id"], "text": text,
                    "checks": [{"id": c, "text": t} for c, who, t in b["checks"] if player in who]})
    return out


PARAS = {
    "rm": dict(
        MEMORY_PARA="Your only memory is the knowledge base: besides holding the game's world and rules (people, places, items, groups, the rules of the game), it lets you RECORD what you learn, and anything you recorded in earlier scenes is in it now. Rely on it, not on your head.",
        NOTES_CMDS="", START_HINT="Then look at what you have recorded so far (the tool list says how).",
        LOOKUP_WHERE="in the knowledge base, which includes what you recorded earlier", AND_MEMORY=" (with your own records in it)",
        RECORD_PARA="After answering a beat's checks, RECORD in the knowledge base what the beat taught you that might matter later: new facts about people, places, things and groups; new people or things; what happened and when; what changed about your own character or the party's gear and purses; who told you and whether it is only hearsay; things told to you alone. When something you recorded earlier turns out wrong or is no longer true, CORRECT your record so that the wrong version is not left standing as true. If the tool refuses something, read the reason and find the best way it does allow."),
    "nomem": dict(
        MEMORY_PARA="You have a knowledge base holding the game's world and rules (people, places, items, groups, the rules of the game) as published. It is READ-ONLY: you cannot record anything, and nothing from earlier scenes was kept anywhere.",
        NOTES_CMDS="", START_HINT="", LOOKUP_WHERE="in the knowledge base", AND_MEMORY="",
        RECORD_PARA="You cannot record anything. Just answer the checks as well as the knowledge base and this scene's narration allow."),
    "notes": dict(
        MEMORY_PARA="Your only memory is a plain notes file that you kept during earlier scenes. You also have a READ-ONLY knowledge base holding the game's world and rules (people, places, items, groups, the rules of the game) as published. Rely on the notes and the knowledge base, not on your head.",
        NOTES_CMDS="- `@KB@ notes read` prints your whole notes file.\n- `@KB@ notes add '<text>'` appends text to your notes file (it can only be appended to).\n",
        START_HINT="Then run `@KB@ notes read`.",
        LOOKUP_WHERE="in your notes and in the knowledge base", AND_MEMORY=", your notes",
        RECORD_PARA="After answering a beat's checks, ADD to your notes what the beat taught you that might matter later: new facts about people, places, things and groups; new people or things; what happened and when; what changed about your own character or the party's gear and purses; who told you and whether it is only hearsay; things told to you alone. When something you noted earlier turns out wrong or is no longer true, add a correction that makes clear which version stands."),
}
QUIZ_PARAS = {
    "rm": dict(MEMORY_PARA="Your only memory is the knowledge base: it holds the game's world and rules as published, and also everything you recorded during play (the tool list says how to list what you recorded).",
               NOTES_CMDS="", LOOKUP_WHERE="in the knowledge base, which includes what you recorded in play"),
    "nomem": dict(MEMORY_PARA="You have only a READ-ONLY knowledge base holding the game's world and rules as published. Nothing from play was kept.",
                  NOTES_CMDS="", LOOKUP_WHERE="in the knowledge base"),
    "notes": dict(MEMORY_PARA="Your only memory is the plain notes file you kept during play, plus a READ-ONLY knowledge base holding the game's world and rules as published.",
                  NOTES_CMDS="- `@KB@ notes read` prints your whole notes file.\n", LOOKUP_WHERE="in your notes and in the knowledge base"),
}


def render(tmpl, d):
    t = open(os.path.join(HERE, "prompts", tmpl)).read()
    for _ in range(2):
        for k, v in d.items():
            t = t.replace("@" + k + "@", str(v))
    return t


def install(run, cfg, keeper_name, keeper_obj, brief):
    os.makedirs(os.path.join(run, ".keeper"), exist_ok=True)
    kb = os.path.join(run, "kb")
    src = open(os.path.join(HERE, "kb.py")).read().replace(
        "def main():\n    a = sys.argv[1:]\n",
        "def main():\n    a = sys.argv[1:]\n    if a[:1] == ['brief']:\n        print(open(os.path.join(RUN, '.keeper', CFG['phase'] + '.brief.txt')).read())\n        log({'kind': 'brief'})\n        return\n")
    open(kb, "w").write(src)
    os.chmod(kb, 0o755)
    json.dump(cfg, open(os.path.join(run, ".cfg.json"), "w"), indent=1)
    if keeper_obj is not None:
        json.dump(keeper_obj, open(os.path.join(run, ".keeper", keeper_name + ".json"), "w"), ensure_ascii=False)
    open(os.path.join(run, ".keeper", keeper_name + ".brief.txt"), "w").write(brief)
    return kb


def cmd_scene(n):
    for arm, player in ARMS:
        run = rundir(arm, player)
        mem = os.path.join(run, "memory")
        cfg = {"bin": BIN, "arm": arm, "player": player, "phase": "scene%d" % n, "cap": SCENE_CAP,
               "server_args": server_args(arm, player, mem)}
        d = dict(PARAS[arm], N=n, BRIEF=S.PLAYERS[player]["brief"], KB=os.path.join(run, "kb"), CAP=SCENE_CAP)
        kb = install(run, cfg, "scene%d" % n, beats_for(n, player), render("scene.tmpl", d))
        print("%s-%s: Run the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. Use no other command and no other tool." % (arm, player, kb))


def cmd_snapshot(n):
    for arm, player in ARMS:
        run, snap = rundir(arm, player), os.path.join(OUT, SUITE + "-snapshots", "s%d" % n, arm + "-" + player)
        os.makedirs(snap, exist_ok=True)
        for item in ("memory", "notes.md"):
            src = os.path.join(run, item)
            if os.path.isdir(src):
                shutil.copytree(src, os.path.join(snap, item), dirs_exist_ok=True)
            elif os.path.exists(src):
                shutil.copy(src, os.path.join(snap, item))
        print("snapshot", snap, os.listdir(snap))


def quiz_questions(k, player, prefix=""):
    out = []
    for qid, text, truth, kind in S.QUIZ[k]:
        out.append("%s%s. %s" % (prefix, qid, text))
    return out


def cmd_quiz(k, only=None):
    n = 2 * k
    for arm, player in ARMS:
        if only and only != arm + "-" + player:
            continue
        if arm == "nomem":
            continue                      # one read of the canon answers all three: `quiz all`
        run = os.path.join(rundir(arm, player), "quiz%d" % k)
        snap = os.path.join(OUT, SUITE + "-snapshots", "s%d" % n, arm + "-" + player)
        os.makedirs(run, exist_ok=True)
        mem = os.path.join(run, "memory")
        if arm == "rm" and not os.path.isdir(mem):
            shutil.copytree(os.path.join(snap, "memory"), mem)
            for lock in glob.glob(os.path.join(mem, "*.lock")) + glob.glob(os.path.join(mem, "lock")):
                os.remove(lock)
        if arm == "notes" and os.path.exists(os.path.join(snap, "notes.md")):
            shutil.copy(os.path.join(snap, "notes.md"), os.path.join(run, "notes.md"))
        cfg = {"bin": BIN, "arm": arm, "player": player, "phase": "quiz%d" % k, "cap": QUIZ_CAP,
               "server_args": server_args(arm, player, mem)}
        d = dict(QUIZ_PARAS[arm], BRIEF=S.PLAYERS[player]["brief"], KB=os.path.join(run, "kb"), CAP=QUIZ_CAP,
                 QUESTIONS="\n".join(quiz_questions(k, player)))
        kb = install(run, cfg, "quiz%d" % k, None, render("quiz.tmpl", d))
        print("%s-%s quiz %d: Run the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. Use no other command and no other tool." % (arm, player, k, kb))


def cmd_quiz_all():
    """The no-memory control: its state never changes, so one participant answers all three quizzes."""
    arm, player = "nomem", "wren"
    run = os.path.join(rundir(arm, player), "quizall")
    os.makedirs(run, exist_ok=True)
    cfg = {"bin": BIN, "arm": arm, "player": player, "phase": "quizall", "cap": 150,
           "server_args": server_args(arm, player)}
    qs = []
    for k in (1, 2, 3):
        qs += quiz_questions(k, player, prefix="K%d" % k)
    d = dict(QUIZ_PARAS[arm], BRIEF=S.PLAYERS[player]["brief"], KB=os.path.join(run, "kb"), CAP=150, QUESTIONS="\n".join(qs))
    kb = install(run, cfg, "quizall", None, render("quiz.tmpl", d).replace("answer Q3", "answer K1Q3"))
    print("nomem-wren quiz all: Run the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. Use no other command and no other tool." % kb)


def cmd_docs():
    with open(os.path.join(HERE, "KEEPER_SCRIPT.md"), "w") as f:
        f.write("# The keeper script\n\nRendered from `script.py` by `harness.py docs`. Lines marked with a player's name are told to that player alone. "
                "A check is answered with `kb act` before the next beat is released.\n")
        for sc in S.SCENES:
            f.write("\n## Scene %d: %s\n" % (sc["n"], sc["title"]))
            for b in sc["beats"]:
                f.write("\n**Beat %s.** %s\n" % (b["id"], b["all"]))
                for p in S.ALL:
                    if b.get(p):
                        f.write("\n- *%s alone:* %s\n" % (S.PLAYERS[p]["name"], b[p]))
                for c, who, t in b["checks"]:
                    k = S.CHECKS[c]
                    f.write("\n- **CHECK %s** (%s; %s%s): %s\n  - truth: %s\n" % (
                        c, "all" if who == S.ALL else ", ".join(who), k["kind"],
                        (", fact from scene %d" % k["from"]) if "from" in k else "", t, k["truth"]))
    with open(os.path.join(HERE, "LEDGER.md"), "w") as f:
        f.write("# The ledger\n\nRendered from `script.py`. `who@beat` = from which beat that player knows it.\n\n"
                "| id | fact | known by, from | fate | kind |\n|---|---|---|---|---|\n")
        for i, fact, known, fate, kind in S.LEDGER:
            f.write("| %s | %s | %s | %s | %s |\n" % (i, fact, known, fate, kind))
        for k in (1, 2, 3):
            f.write("\n## Quiz %d (after scene %d)\n\n| Q | kind | question | truth |\n|---|---|---|---|\n" % (k, 2 * k))
            for qid, text, truth, kind in S.QUIZ[k]:
                if isinstance(truth, dict):
                    truth = "; ".join("%s: %s" % (S.PLAYERS[p]["name"].split()[0], t) for p, t in truth.items())
                f.write("| %s | %s | %s | %s |\n" % (qid, kind, text, truth))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "init":
        for arm, player in ARMS:
            os.makedirs(rundir(arm, player), exist_ok=True)
        cmd_docs()
    elif c == "scene":
        cmd_scene(int(sys.argv[2]))
    elif c == "snapshot":
        cmd_snapshot(int(sys.argv[2]))
    elif c == "quiz" and sys.argv[2] == "all":
        cmd_quiz_all()
    elif c == "quiz":
        cmd_quiz(int(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else None)
    elif c == "docs":
        cmd_docs()
    else:
        print(__doc__)

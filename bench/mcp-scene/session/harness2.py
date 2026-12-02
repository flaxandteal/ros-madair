#!/usr/bin/env python3
"""Harness of the SECOND Cairn session run: the first run's script, scenes, beats, checks, prompts
and quizzes, on a server that shows every model's fields up front, in two arms:

  fields   --memory-fields on (the default), no text cap
  cap      the same, plus --memory-text-cap 10 (experimental)

Three players in each (Wren, Corvin, Isolde), as the first run's RM arm. The world, the player
tier, the keys and the embedding model are the FIRST run's, read in place (`cairn-session/`);
everything this run writes goes under `cairn-session-2/`. Nothing here calls a model.

  harness2.py scene N        arm every run directory for scene N; prints the line each participant is started with
  harness2.py snapshot N     copy every memory directory as it stands after scene N
  harness2.py quiz K         quiz K (1, 2, 3: the first run's questions) on the snapshot after scene 2K
  harness2.py quizx          quiz X (`script2.py`) on the snapshot after scene 6: both arms, and the first
                             run's three RM layers and its notes file (copies; the first run is not touched)
  harness2.py docs           write LEDGER-2.md beside this file

The server binary is `RM_SESSION_BIN`, else `cairn-session-2/bin/ros-madair-mcp` (a copy of the
`--features vectors` build: a later `cargo test` rebuilds the one in `target/` without vectors).
"""
import sys, os, glob, shutil
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script as S, script2 as X, harness as H

BASE = H.OUT                                               # the first run: heads, graphs, keys (read only)
OUT2 = os.path.join(H.DATA, "cairn-session-2")
BIN = os.environ.get("RM_SESSION_BIN", os.path.join(OUT2, "bin", "ros-madair-mcp"))
PLAYERS = ("wren", "corvin", "isolde")
ARMS = [(arm, p) for arm in ("fields", "cap") for p in PLAYERS]
EXTRA = {"fields": [], "cap": ["--memory-text-cap", "10"],
         "run1-rm": ["--memory-fields", "off"],            # the first run's server: no field list, no cap
         "run1-notes": [], "none": []}
SCENE_CAP, QUIZ_CAP = H.SCENE_CAP, H.QUIZ_CAP


def pub(name):
    return open(os.path.join(BASE, "keys", name + ".pub")).read().strip()


def server_args(arm, player, memory=None):
    a = ["--layer", os.path.join(BASE, "heads", "player"), "--graphs", os.path.join(BASE, "graphs-player"),
         "--vectors-model", H.MODEL, "--strict", "--signer", pub("publisher")]
    if memory:
        a += ["--signer", pub(player), "--memory", memory, "--memory-key", os.path.join(BASE, "keys", player + ".key")]
        a += EXTRA[arm]
    return a


def rundir(arm, player):
    return os.path.join(OUT2, "runs", arm + "-" + player)


def start_line(label, kb):
    print("%s: Run the command `%s brief` with the Bash tool and follow the instructions it prints, exactly. "
          "Use no other command and no other tool." % (label, kb))


def cmd_scene(n):
    for arm, player in ARMS:
        run = rundir(arm, player)
        os.makedirs(run, exist_ok=True)
        mem = os.path.join(run, "memory")
        cfg = {"bin": BIN, "arm": arm, "player": player, "phase": "scene%d" % n, "cap": SCENE_CAP,
               "server_args": server_args(arm, player, mem)}
        d = dict(H.PARAS["rm"], N=n, BRIEF=S.PLAYERS[player]["brief"], KB=os.path.join(run, "kb"), CAP=SCENE_CAP)
        kb = H.install(run, cfg, "scene%d" % n, H.beats_for(n, player), H.render("scene.tmpl", d))
        start_line("%s-%s scene %d" % (arm, player, n), kb)


def cmd_snapshot(n):
    for arm, player in ARMS:
        snap = os.path.join(OUT2, "runs-snapshots", "s%d" % n, arm + "-" + player)
        os.makedirs(snap, exist_ok=True)
        shutil.copytree(os.path.join(rundir(arm, player), "memory"), os.path.join(snap, "memory"), dirs_exist_ok=True)
        print("snapshot", snap)


def copy_memory(src, dst):
    if not os.path.isdir(dst):
        shutil.copytree(src, dst)
        for lock in glob.glob(os.path.join(dst, "*.lock")) + glob.glob(os.path.join(dst, "lock")):
            os.remove(lock)


def quiz_run(label, arm, player, run, phase, questions, memory_from=None, notes_from=None):
    os.makedirs(run, exist_ok=True)
    mem = None
    if memory_from:
        mem = os.path.join(run, "memory")
        copy_memory(memory_from, mem)
    if notes_from:
        shutil.copy(notes_from, os.path.join(run, "notes.md"))
    # kb.py knows the arms "notes" (it has the notes commands) and anything else (it has not).
    cfg = {"bin": BIN, "arm": "notes" if notes_from else arm, "player": player, "phase": phase, "cap": QUIZ_CAP,
           "server_args": server_args(arm, player, mem)}
    d = dict(H.QUIZ_PARAS["notes" if notes_from else "rm"], BRIEF=S.PLAYERS[player]["brief"], KB=os.path.join(run, "kb"),
             CAP=QUIZ_CAP, QUESTIONS="\n".join(questions))
    text = H.render("quiz.tmpl", d)
    if phase == "quizx":
        text = text.replace("answer Q3", "answer X3")
    kb = H.install(run, cfg, phase, None, text)
    start_line(label, kb)


def cmd_quiz(k):
    for arm, player in ARMS:
        snap = os.path.join(OUT2, "runs-snapshots", "s%d" % (2 * k), arm + "-" + player, "memory")
        quiz_run("%s-%s quiz %d" % (arm, player, k), arm, player, os.path.join(rundir(arm, player), "quiz%d" % k),
                 "quiz%d" % k, H.quiz_questions(k, player), memory_from=snap)


def cmd_quizx():
    qs = ["%s. %s" % (q[0], q[2]) for q in X.XQUIZ]
    for arm, player in ARMS:
        snap = os.path.join(OUT2, "runs-snapshots", "s6", arm + "-" + player, "memory")
        quiz_run("%s-%s quiz X" % (arm, player), arm, player, os.path.join(rundir(arm, player), "quizx"), "quizx", qs, memory_from=snap)
    for player in PLAYERS:
        snap = os.path.join(BASE, "runs-snapshots", "s6", "rm-" + player, "memory")
        quiz_run("run1-rm-%s quiz X" % player, "run1-rm", player, os.path.join(OUT2, "runs", "run1-rm-" + player, "quizx"), "quizx", qs, memory_from=snap)
    quiz_run("run1-notes-wren quiz X", "run1-notes", "wren", os.path.join(OUT2, "runs", "run1-notes-wren", "quizx"), "quizx", qs,
             notes_from=os.path.join(BASE, "runs-snapshots", "s6", "notes-wren", "notes.md"))


def cmd_docs():
    with open(os.path.join(HERE, "LEDGER-2.md"), "w") as f:
        f.write("# The ledger, second run: what is added\n\nRendered from `script2.py` by `harness2.py docs`. The first run's ledger "
                "(`LEDGER.md`), keeper script, checks and three quizzes are used unchanged. Added: **quiz X**, asked after scene 6. "
                "Each question is answered (i) by a fresh participant on a copy of each player's memory, and (ii) by ONE fixed "
                "structured read of that memory with no model involved (`structured.py`); for the notes-file control the "
                "equivalent of (ii) is a grep. These questions, their answers and the fixed reads were written and committed "
                "before either arm was played.\n")
        for qid, facts, text, truth, field, read, grep in X.XQUIZ:
            f.write("\n## %s (ledger %s)\n\n- **Asked:** %s\n- **Answer:** %s\n- **Field in the Cairn models:** %s\n"
                    "- **Fixed structured read:** %s\n- **Notes file, by grep:** %s\n" % (qid, facts, text, truth, field, read, grep))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "scene":
        cmd_scene(int(sys.argv[2]))
    elif c == "snapshot":
        cmd_snapshot(int(sys.argv[2]))
    elif c == "quiz":
        cmd_quiz(int(sys.argv[2]))
    elif c == "quizx":
        cmd_quizx()
    elif c == "docs":
        cmd_docs()
    else:
        print(__doc__)

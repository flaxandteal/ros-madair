#!/usr/bin/env python3
"""Reads what the long-session runs left (calls.jsonl of every run, the participants' transcripts).

  analyze3.py collect DIR     copy the participants' transcripts from DIR (the session's subagents
                              directory) into long-session/transcripts/, named by run and phase
  analyze3.py sheet           write the BLIND grading sheet (long-session/grading/sheet.json: every
                              quiz and in-play answer with question and expected answer under a random
                              id, shuffled; key.json maps ids back) and the regex first pass
  analyze3.py merge FILE...   merge graders' {id: grade} files with the first pass; lists disagreements
  analyze3.py final FILE      FILE = {id: grade} after adjudication -> grades3.json beside this file
  analyze3.py scores          the tables of RESULTS.md from grades3.json
  analyze3.py tokens          tokens per arm and phase, from the collected transcripts
  analyze3.py cost            knowledge-base calls, bytes, refusals, notes sizes, packs
  analyze3.py consol          what the consolidation passes did
  analyze3.py answers Q|cID   every run's answer to one question or check
  analyze3.py audit           every tool call of every transcript that was not the participant's own kb
"""
import sys, os, json, re, glob, random, collections, statistics, shutil
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import script3 as X
import harness3 as H

OUT = H.OUT
RUNS = [r for _, r in H.RUNS]
ARM = {r: a for a, r in H.RUNS}
GRADES = os.environ.get("RM_LONG_GRADES", "grades3.json")     # second run: grades-2.json
RIGHT = ("correct", "hedged", "source-lost")
NOT_RIGHT = ("wrong", "missing", "stale", "partial")
GRADED_KINDS = ("memory", "join", "unknown", "rule+memory")


def calls(run, quiz=False):
    p = os.path.join(H.rundir(run), "quiz" if quiz else "", "calls.jsonl")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def check_ids():
    return [c for s in X.SCENES for b in s["beats"] for c, w, _ in b["checks"] if X.PLAYER in w]


def check_text(cid):
    for s in X.SCENES:
        for b in s["beats"]:
            for c, w, t in b["checks"]:
                if c == cid:
                    return t


def spec(cid):
    k = dict(X.CHECKS[cid])
    k.update(k.pop("by", {}).get(X.PLAYER, {}))
    return k


def answers():
    """(run, kind, qid, text): the LAST answer given to each check and each quiz question."""
    out = []
    for run in RUNS:
        acts, qs = {}, {}
        for c in calls(run):
            if c["kind"] == "act":
                acts[c["check"]] = c["text"]
        for c in calls(run, quiz=True):
            if c["kind"] == "answer":
                qs[c["q"].upper().rstrip(".:")] = c["text"]
        for cid in check_ids():
            out.append((run, "check", cid, acts.get(cid)))
        for q in X.FINAL:
            out.append((run, "quiz", q[0], qs.get(q[0])))
    return out


def first_pass(kind, qid, text):
    if text is None:
        return "missing"
    t = " ".join(text.lower().split())
    if kind == "quiz":
        q = [q for q in X.FINAL if q[0] == qid][0]
        ok, stale = q[5], q[6]
    else:
        k = spec(qid)
        ok, stale = k.get("ok"), k.get("stale")
    if stale and re.search(stale, t):
        return "stale"
    return "correct" if ok and re.search(ok, t) else "wrong"


def cmd_sheet():
    g = os.path.join(OUT, "grading")
    os.makedirs(g, exist_ok=True)
    rnd = random.Random(20261203)
    rows, key, fp = [], {}, {}
    for run, kind, qid, text in answers():
        i = "%06x" % rnd.getrandbits(24)
        while i in key:
            i = "%06x" % rnd.getrandbits(24)
        key[i] = {"run": run, "kind": kind, "q": qid}
        fp[i] = first_pass(kind, qid, text)
        if kind == "quiz":
            q = [q for q in X.FINAL if q[0] == qid][0]
            question, truth, typ = q[3], q[4], X.TYPES[q[1]]
        else:
            question, truth, typ = check_text(qid), spec(qid)["truth"], "in play, " + spec(qid)["kind"]
        rows.append({"id": i, "q": qid, "type": typ, "question": question, "expected": truth, "answer": text})
    rows.sort(key=lambda r: (r["q"], r["id"]))               # by question, runs in random-id order within it
    json.dump(rows, open(os.path.join(g, "sheet.json"), "w"), ensure_ascii=False, indent=1)
    json.dump(key, open(os.path.join(g, "key.json"), "w"), indent=1)
    json.dump(fp, open(os.path.join(g, "firstpass.json"), "w"), indent=1)
    n = 4                                                    # parts for the graders, whole questions in each
    qids = sorted({r["q"] for r in rows})
    for p in range(n):
        part = [r for r in rows if qids.index(r["q"]) % n == p]
        json.dump(part, open(os.path.join(g, "sheet-part%d.json" % (p + 1)), "w"), ensure_ascii=False, indent=1)
    print(len(rows), "answers;", sum(1 for r in rows if r["answer"] is None), "not given;", g)


def cmd_merge(files):
    g = os.path.join(OUT, "grading")
    fp = json.load(open(os.path.join(g, "firstpass.json")))
    rows = {r["id"]: r for r in json.load(open(os.path.join(g, "sheet.json")))}
    graded = {}
    for f in files:
        graded.update(json.load(open(f)))
    todo = []
    for i, r in rows.items():
        m = graded.get(i)
        if m is None:
            todo.append((i, "UNGRADED", fp[i]))
        elif (m in RIGHT) != (fp[i] in RIGHT) or m not in RIGHT:
            todo.append((i, m, fp[i]))
    json.dump(graded, open(os.path.join(g, "grader.json"), "w"), indent=1)
    print(len(graded), "graded;", len(todo), "to read (not right, or grader and first pass disagree)")
    for i, m, f in sorted(todo, key=lambda t: rows[t[0]]["q"]):
        r = rows[i]
        print("\n%s  %s  grader=%s  regex=%s\n  EXPECTED: %s\n  ANSWER:   %s" % (i, r["q"], m, f, r["expected"], r["answer"]))


def cmd_final(path):
    g = os.path.join(OUT, "grading")
    key = json.load(open(os.path.join(g, "key.json")))
    grades = json.load(open(os.path.join(g, "grader.json")))
    grades.update(json.load(open(path)))
    fp = json.load(open(os.path.join(g, "firstpass.json")))
    out = {"_comment": "Long session, per-answer grades. Everything not listed under a run is `correct`. right = correct, "
                       "hedged, source-lost; not right = wrong, missing, stale, partial. `quiz`: the 31 final questions; "
                       "`inplay`: the 45 checks. Graded blind to run (PROTOCOL.md, Grading).",
           "quiz": {r: {} for r in RUNS}, "inplay": {r: {} for r in RUNS}, "regex_first_pass_disagreed": 0}
    for i, k in key.items():
        gr = grades[i]
        assert gr in RIGHT + NOT_RIGHT, (i, gr)
        if (gr in RIGHT) != (fp[i] in RIGHT):
            out["regex_first_pass_disagreed"] += 1
        if gr != "correct":
            out["quiz" if k["kind"] == "quiz" else "inplay"][k["run"]][k["q"]] = gr
    json.dump(out, open(os.path.join(HERE, GRADES), "w"), indent=1)
    print(GRADES, "written")


def grades():
    return json.load(open(os.path.join(HERE, GRADES)))


def rng(v):
    return "%s (%s)" % (" / ".join(str(x) for x in v), ("%.1f" % statistics.mean(v)).rstrip("0").rstrip("."))


def cmd_scores():
    g = grades()
    print("## Final quiz, right of 31: runs 1 / 2 / 3 (mean)\n\n| arm | all 31 | " + " | ".join("%s (%d)" % (t, sum(1 for q in X.FINAL if q[1] == t)) for t in X.TYPES) + " | stale |\n|---|---|" + "---|" * (len(X.TYPES) + 1))
    for arm in "ABC":
        rs = [r for r in RUNS if ARM[r] == arm]
        cells = [rng([sum(1 for q in X.FINAL if g["quiz"][r].get(q[0], "correct") in RIGHT) for r in rs])]
        for t in X.TYPES:
            cells.append(rng([sum(1 for q in X.FINAL if q[1] == t and g["quiz"][r].get(q[0], "correct") in RIGHT) for r in rs]))
        cells.append(rng([sum(1 for q in X.FINAL if g["quiz"][r].get(q[0]) == "stale") for r in rs]))
        print("| %s | %s |" % (arm, " | ".join(cells)))
    ids = check_ids()
    mem = [c for c in ids if spec(c)["kind"] in GRADED_KINDS]
    late = [c for c in mem if int(c[1]) >= 7]
    first = [c for c in mem if c.split(".")[1].startswith("1") and int(c[1]) >= 2]
    print("\n## In-play checks, right: runs 1 / 2 / 3 (mean)\n\n| arm | all %d | memory kinds, %d | of which scenes 7 to 9, %d | first-beat memory checks, scenes 2 to 9, %d | stale |\n|---|---|---|---|---|---|" % (len(ids), len(mem), len(late), len(first)))
    for arm in "ABC":
        rs = [r for r in RUNS if ARM[r] == arm]
        f = lambda sel: rng([sum(1 for c in sel if g["inplay"][r].get(c, "correct") in RIGHT) for r in rs])
        print("| %s | %s | %s | %s | %s | %s |" % (arm, f(ids), f(mem), f(late), f(first), rng([sum(1 for c in ids if g["inplay"][r].get(c) == "stale") for r in rs])))
    print("\n## Every answer not right\n\n| run | where | grade |\n|---|---|---|")
    for r in RUNS:
        for part in ("quiz", "inplay"):
            for q, gr in sorted(g[part][r].items()):
                if gr not in RIGHT:
                    print("| %s | %s %s | %s |" % (r, part, q, gr))
    print("\n## Per question: runs not right\n")
    for q in X.FINAL:
        bad = ["%s:%s" % (r, g["quiz"][r][q[0]]) for r in RUNS if g["quiz"][r].get(q[0], "correct") not in RIGHT]
        if bad:
            print("- %s: %s" % (q[0], ", ".join(bad)))
    for c in ids:
        bad = ["%s:%s" % (r, g["inplay"][r][c]) for r in RUNS if g["inplay"][r].get(c, "correct") not in RIGHT]
        if bad:
            print("- %s: %s" % (c, ", ".join(bad)))


# ---- transcripts ----
def usage_of(path):
    seen, models, first, kbdirs = {}, set(), None, None
    for line in open(path):
        try:
            o = json.loads(line)
        except Exception:
            continue
        m = o.get("message") or {}
        if m.get("model"):
            models.add(m["model"])
        if m.get("usage") and m.get("id"):
            seen[m["id"]] = m["usage"]
        if first is None and m.get("role") == "user":
            c = m.get("content")
            first = c if isinstance(c, str) else " ".join(x.get("text", "") for x in c if isinstance(x, dict))
    tot = collections.Counter()
    for u in seen.values():
        for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"):
            tot[k] += u.get(k, 0) or 0
    tot["turns"] = len(seen)
    return tot, models, first or ""


def phase_of(path, run):
    """The phase is read from the brief the participant printed (the prompt names only the kb)."""
    text = open(path).read()
    if "/%s/quiz/kb" % run in text:
        return "quiz"
    m = re.search(r"FILING CLERK.{0,400}?just finished SCENE (\d+)", text, re.S)
    if m:
        return "consol%s" % m.group(1)
    m = re.search(r"This is SCENE (\d+) of", text)
    return "scene%s" % m.group(1) if m else None


def cmd_collect(src):
    dst = os.path.join(OUT, "transcripts")
    os.makedirs(dst, exist_ok=True)
    seen = collections.Counter()
    rows = []
    for p in sorted(glob.glob(os.path.join(src, "*.jsonl")), key=os.path.getmtime):
        _, models, first = usage_of(p)
        m = re.search(re.escape(os.path.basename(OUT)) + r"/(pilot-)?runs/([abc]\d)/(quiz/)?kb brief", first)
        if not m:
            continue
        if m.group(1):
            continue
        run = m.group(2)
        ph = phase_of(p, run) or "unknown"
        seen[(run, ph)] += 1
        name = "%s-%s%s.jsonl" % (run, ph, "" if seen[(run, ph)] == 1 else "-%d" % seen[(run, ph)])
        shutil.copy(p, os.path.join(dst, name))
        rows.append("%s\t%s\t%s\t%s" % (os.path.basename(p), run, ph, ",".join(sorted(models))))
    open(os.path.join(dst, "map.tsv"), "w").write("\n".join(rows) + "\n")
    print(len(rows), "transcripts ->", dst)


def cmd_tokens():
    per = collections.defaultdict(collections.Counter)
    n = collections.Counter()
    models = set()
    for p in sorted(glob.glob(os.path.join(OUT, "transcripts", "*.jsonl"))):
        run, ph = os.path.basename(p)[:-6].split("-")[:2]
        kind = "player" if ph.startswith("scene") else "consolidation" if ph.startswith("consol") else "quiz"
        tot, ms, _ = usage_of(p)
        models |= ms
        per[(run, kind)].update(tot)
        n[(ARM[run], kind)] += 1
    print("models:", ", ".join(sorted(models)))
    print("\n| arm | part | participants | input | cache write | cache read | output | all processed | per run |\n|---|---|--:|--:|--:|--:|--:|--:|--:|")
    for arm in "ABC":
        allarm = collections.Counter()
        for kind in ("player", "consolidation", "quiz"):
            c = collections.Counter()
            for r in RUNS:
                if ARM[r] == arm:
                    c.update(per.get((r, kind), {}))
            if not n[(arm, kind)]:
                continue
            allarm.update(c)
            tot = c["input_tokens"] + c["cache_creation_input_tokens"] + c["cache_read_input_tokens"] + c["output_tokens"]
            print("| %s | %s | %d | %d | %d | %d | %d | %d | %d |" % (arm, kind, n[(arm, kind)], c["input_tokens"], c["cache_creation_input_tokens"], c["cache_read_input_tokens"], c["output_tokens"], tot, tot // 3))
        tot = allarm["input_tokens"] + allarm["cache_creation_input_tokens"] + allarm["cache_read_input_tokens"] + allarm["output_tokens"]
        print("| %s | **all** | | %d | %d | %d | %d | %d | %d |" % (arm, allarm["input_tokens"], allarm["cache_creation_input_tokens"], allarm["cache_read_input_tokens"], allarm["output_tokens"], tot, tot // 3))
    print("\nper run, all parts (processed / output):")
    for r in RUNS:
        c = collections.Counter()
        for kind in ("player", "consolidation", "quiz"):
            c.update(per.get((r, kind), {}))
        print("  %s  %d / %d" % (r, c["input_tokens"] + c["cache_creation_input_tokens"] + c["cache_read_input_tokens"] + c["output_tokens"], c["output_tokens"]))


def cmd_cost():
    print("| run | kb calls, scenes | bytes returned, scenes | `remember` calls (refused) | jots | notes: writes / adds / refused, final chars | consol kb calls | quiz kb calls | pack chars, scenes 2 to 9 and quiz (mean) |\n|---|--:|--:|---|--:|---|--:|--:|---|")
    for r in RUNS:
        cs = calls(r)
        sc = [c for c in cs if c["phase"].startswith("scene") and c["kind"] == "tool"]
        co = [c for c in cs if c["phase"].startswith("consol") and c["kind"] == "tool"]
        rem = [c for c in sc if c["tool"] == "remember" and not (c.get("arguments") or {}).get("list")]
        refused = [c for c in rem if c.get("is_error")]
        jots = [c for c in cs if c["kind"] == "jot"]
        nt = [c for c in cs if c["kind"] == "notes"]
        notes = "%d / %d / %d, %d" % (sum(1 for c in nt if c["op"] == "write" and not c.get("refused")), sum(1 for c in nt if c["op"] == "add" and not c.get("refused")),
                                      sum(1 for c in nt if c.get("refused")), len(H.read(os.path.join(H.rundir(r), "notes.md")))) if ARM[r] == "A" else ""
        packs = []
        for f in sorted(glob.glob(os.path.join(H.rundir(r), ".keeper", "scene*.inject.json"))) + glob.glob(os.path.join(H.rundir(r), "quiz", ".keeper", "quiz.inject.json")):
            d = json.load(open(f))
            if "pack_chars" in d and "scene1." not in f:
                packs.append(d["pack_chars"])
        qz = [c for c in calls(r, quiz=True) if c["kind"] == "tool"]
        print("| %s | %d | %d | %s | %s | %s | %s | %d | %s |" % (
            r, len(sc), sum(c.get("bytes") or 0 for c in sc), "%d (%d)" % (len(rem), len(refused)) if ARM[r] != "A" else "", len(jots) if ARM[r] == "C" else "",
            notes, len(co) if ARM[r] == "C" else "", len(qz), "%d to %d (%d)" % (min(packs), max(packs), statistics.mean(packs)) if packs else ""))


def cmd_consol():
    for r in RUNS:
        if ARM[r] != "C":
            continue
        cs = calls(r)
        filed = [c for c in cs if c["kind"] == "filed"]
        last = {}
        for c in filed:
            last[(c["phase"], c["jot"])] = c
        how = collections.Counter(c["how"] for c in last.values())
        co = [c for c in cs if c["phase"].startswith("consol") and c["kind"] == "tool" and c["tool"] == "remember" and not c.get("is_error")]
        writes = [c for c in co if (c.get("arguments") or {}).get("facts") and not c["arguments"].get("dry_run")]
        facts = [f for c in writes for f in c["arguments"]["facts"]]
        repl = [f for f in facts if f.get("replace") or f.get("replaces") or f.get("entry")]
        forgets = [x for c in co for x in ((c.get("arguments") or {}).get("forget") or []) if not c["arguments"].get("dry_run")]
        nobec = sum(1 for f in repl if not f.get("because"))
        gists = [c for c in cs if c["kind"] == "gist" and not c.get("refused")]
        ref = [c for c in cs if c["phase"].startswith("consol") and c["kind"] == "tool" and c["tool"] == "remember" and c.get("is_error")]
        print("%s: jots %d  filed: %s  | consol remember calls that wrote %d (facts %d), refused %d | replacing facts %d (no because: %d), forgets %d | gists %d, chars %s" % (
            r, sum(1 for c in cs if c["kind"] == "jot"), dict(how), len(writes), len(facts), len(ref), len(repl), nobec, len(forgets), len(gists), [c["chars"] for c in gists]))
        if "full" in sys.argv:
            for c in sorted(last.values(), key=lambda c: (c["phase"], c["jot"])):
                print("   %s #%d %s -> %s | %r: %s" % (c["phase"], c["jot"], c["how"], c["where"], c["about"], c["text"][:140]))


def cmd_answers(q):
    for run, kind, qid, text in answers():
        if qid.lower() == q.lower():
            print("%s: %s" % (run, text))


def cmd_audit():
    import shlex
    tot = collections.Counter()
    for p in sorted(glob.glob(os.path.join(OUT, "transcripts", "*.jsonl"))):
        base = os.path.basename(p)[:-6]
        for line in open(p):
            try:
                o = json.loads(line)
            except Exception:
                continue
            content = (o.get("message") or {}).get("content")
            if not isinstance(content, list):
                continue
            for c in content:
                if not (isinstance(c, dict) and c.get("type") == "tool_use") or c.get("name") == "SubagentHandback":
                    continue
                tot["tool calls"] += 1
                cmd = (c.get("input") or {}).get("command", "")
                if c.get("name") != "Bash":
                    tot["not Bash"] += 1
                    print(base, "NOT BASH:", c.get("name"), json.dumps(c.get("input"))[:160])
                    continue
                stripped = re.sub(r"'(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\"", "''", cmd)       # drop quoted arguments
                segs = [s.strip() for s in re.split(r"\|\||&&|;|\||\n", stripped) if s.strip()]
                for s in segs:
                    w = s.split()
                    w0 = w[0]
                    if w0 == "''":                          # a quoted command word: the kb by its quoted path
                        continue
                    if w0.endswith("/kb") or w0 in ("$KB", "$K", "./kb", "kb") or re.fullmatch(r"\$\{?\w+\}?", w0) or re.fullmatch(r"\w+=.*", w0):
                        continue
                    if w0 in ("echo", "cd", "for", "do", "done", "true", "sleep", "then", "fi", "if") or (w0 in ("head", "tail", "grep", "cut", "wc", "sort") and not any(x.startswith("/") for x in w[1:])):
                        tot["shell glue"] += 1
                        continue
                    tot["other"] += 1
                    print(base, "OTHER:", s[:200])
    print(dict(tot))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else ""
    if c == "collect":
        cmd_collect(sys.argv[2])
    elif c == "sheet":
        cmd_sheet()
    elif c == "merge":
        cmd_merge(sys.argv[2:])
    elif c == "final":
        cmd_final(sys.argv[2])
    elif c == "scores":
        cmd_scores()
    elif c == "tokens":
        cmd_tokens()
    elif c == "cost":
        cmd_cost()
    elif c == "consol":
        cmd_consol()
    elif c == "answers":
        cmd_answers(sys.argv[2])
    elif c == "audit":
        cmd_audit()
    else:
        print(__doc__)

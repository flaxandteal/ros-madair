#!/usr/bin/env python3
"""WP0.4 runner: Neo4j (Cypher) and DuckDB (SQL/PGQ via duckpgq, plus plain SQL) on the SPEC
query set, warm, 20 seeds, SPEC result format.

  python -I run.py --corpus DIR --duckdb DB --scale LABEL [--systems neo4j,duckpgq,duckdb-sql]
                   [--runs 5] [--queries Q1,...] [--bbox minx,miny,maxx,maxy] [--timeout 120]
                   [--out RESULTS_DIR] [--merge]

--queries takes Q1..Q7, C1..C3, F1, F2 (every bucket in DIR/frontier.json) or one bucket as
F1@100 / F2@1000. F1/F2 are skipped with a message when DIR has no frontier.json; the file
is refused if its corpus_fingerprint differs from READY / stats.json+seeds.json. Each bucket
is one record, query "F1@<bucket>" / "F2@<bucket>". For duckdb-sql F1/F2 the record also
carries threads1_p50_ms / threads1_p95_ms (same timing protocol after SET threads=1), since
Neo4j Community runs each query on one thread.
--check-only runs the guards and builds the reference answers, then exits without timing.
--merge keeps the records already in the output file for queries not run this time (refused
if their corpus_fingerprint differs).

DIR holds stats.json, seeds.json and params.json (C1 bbox). Neo4j must already be up
(neo4j_ctl.py start). Writes RESULTS_DIR/{neo4j,duckpgq,duckdb-sql}-LABEL.json.

Corpus guard: refuses to run unless every n_<Model>/e_<pred> count in the DuckDB file (and
every Neo4j label/type count) equals DIR/stats.json. scale_edges = stats.json edges_total.
Every record carries corpus_fingerprint = sha256(stats.json bytes + seeds.json bytes), the
value make_corpus.sh writes into READY (corpus_fingerprint_sha1 kept for older records).

Timing: per (system, query), one global warm-up pass over every seed first (JIT / caches);
then per seed, 1 warm-up then --runs timed executions; the seed's time is the median of
its timed runs; p50/p95 are over the 20 seed times (p95 = nearest rank, i.e. 19th of 20).
Seedless queries (C1, C3, F2) use 20 timed runs after 1 warm-up instead. Times are client wall
clock including fetching every row (Neo4j: Bolt round trip on localhost; DuckDB: in-process).
Neo4j server-side time (result_available_after + result_consumed_after) is also recorded.

Every answer set is compared across systems and against an independent hop-by-hop
expansion (plain SQL, one hop at a time in DuckDB), which also yields hop_frontier.
"""
import argparse, hashlib, json, math, os, re, statistics, sys, threading, time

import duckdb

HERE = os.path.dirname(os.path.abspath(__file__))
QUERIES = ["Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "C1", "C2", "C3", "F1", "F2"]
SEEDLESS = {"C1", "C3", "F2"}
BBOXED = {"C1", "F2"}
FRONTIER = {"F1", "F2"}
UUID = re.compile(r"^[0-9a-fA-F-]{36}$")
INTO_BUILDING = {("Person", "lives_at"), ("Organisation", "holds_keys_for"), ("Policy", "covers")}

# Hop plans for the reference expansion / frontier: ('path', [(pred, dir), ...]) or
# ('trans', pred, max_depth). dir 'f' = src->tgt, 'r' = tgt->src.
PLANS = {
    "Q1": ("trans", "see_also", 4),
    "Q2": ("trans", "derived_from", 10),
    "Q3": ("path", [("sense", "f"), ("gloss", "f"), ("example", "f"), ("contributor", "f")]),
    "Q4": ("path", [("keyholder", "f"), ("member_of", "f"), ("holds_keys_for", "f")]),
    "Q5": ("trans", "parent", 8),
    "Q6": ("path", [("insured_by", "f"), ("insurer", "f"), ("insurer", "r"), ("covers", "f")]),
    "Q7": ("path", [("lives_at", "r"), ("carer", "f"), ("lives_at", "f")]),
    "C2": ("path", [("*building", "r")]),
    "F1": ("path", [("member_of", "r"), ("lives_at", "f"), ("keyholder", "f")]),
    "F2": ("path", [("keyholder", "f"), ("member_of", "f")]),  # after the bbox scan
}
EXCLUDE_SEED = {"Q1", "Q4"}
ROOT_ONLY = {"Q2", "Q5"}
# Notes keyed by (system, query); "*" = every system.
NOTES = {
    ("*", "Q1"): "seed excluded from the answer (SPEC)",
    ("neo4j", "Q1"): "var-length *1..4 (trail semantics; same reachable set as walks within depth 4), seed filtered",
    ("duckpgq", "Q1"): "ANY SHORTEST ->{1,4}; seed never returned (shortest self-path has length 0)",
    ("duckdb-sql", "Q1"): "recursive CTE to depth 4, seed filtered",
    ("*", "Q2"): "returns the root only (ancestor with no outgoing derived_from) (SPEC)",
    ("duckpgq", "Q2"): "ANY SHORTEST ->{1,10} + SQL NOT EXISTS anti-join for the root",
    ("duckdb-sql", "Q2"): "recursive CTE to depth 10 + NOT EXISTS for the root",
    ("*", "Q5"): "returns the root only (ancestor with no outgoing parent) (SPEC)",
    ("duckpgq", "Q5"): "ANY SHORTEST ->{1,8} + SQL NOT EXISTS anti-join for the root",
    ("duckdb-sql", "Q5"): "recursive CTE to depth 8 + NOT EXISTS for the root",
    ("*", "Q4"): "seed excluded from the answer",
    ("*", "Q6"): "the seed's own policy counts among 'Policies with that insurer'",
    ("neo4j", "Q6"): "two MATCH clauses so relationship-uniqueness cannot drop the seed's own :insurer edge",
    ("neo4j", "Q7"): "two MATCH clauses so relationship-uniqueness cannot drop a self-carer",
    ("*", "C1"): "seedless: p50/p95 over 20 timed runs; inclusive bbox",
    ("neo4j", "C1"): "point.withinBBox on POINT-indexed b.location (composite (role,lng) range index also present)",
    ("duckpgq", "C1"): "single-vertex GRAPH_TABLE pattern with filter",
    ("duckdb-sql", "C1"): "plain SQL filter, no spatial index",
    ("duckpgq", "C2"): "UNION of one GRAPH_TABLE pattern per predicate into Building (lives_at, holds_keys_for, covers)",
    ("duckdb-sql", "C2"): "UNION over the three edge tables into Building",
    ("*", "C3"): "seedless: p50/p95 over 20 timed runs; real aggregate, rows_out = organisations with >=1 keyholder",
    ("duckpgq", "C3"): "GRAPH_TABLE pattern + SQL GROUP BY",
}
NOTES.update({
    ("*", "F1"): "frontier dimension: hop_frontier = [members, buildings, keyholders]; p50/p95 over the bucket's seeds",
    ("*", "F2"): "frontier dimension, seedless: p50/p95 over 20 timed runs; hop_frontier = [buildings, keyholders, organisations]; inclusive bbox, any role",
    ("neo4j", "F2"): "point.withinBBox on POINT-indexed b.location",
    ("duckpgq", "F2"): "bbox filter inside the GRAPH_TABLE vertex pattern",
    ("duckdb-sql", "F2"): "plain SQL filter, no spatial index",
})
VAR_LEN = {"Q1", "Q2", "Q5"}


def asymmetry(system, q, duck_threads):
    if system == "neo4j":
        return ("timed client-side over Bolt (localhost) incl. Python record materialisation; "
                "server_p50_ms is integer ms; Community runtime is single-threaded per query; "
                "Cypher parameterised, plan cached after warm-up")
    a = (f"timed in-process (no network); DuckDB threads={duck_threads}; "
         "SQL re-planned every run with the seed as a literal")
    if system == "duckpgq" and q in VAR_LEN:
        a += "; ANY SHORTEST rebuilds its CSR on every query (cost ~independent of thread count)"
    return a
DIALECT = {"duckpgq": "sqlpgq", "duckdb-sql": "sql", "neo4j": "cypher"}


def read(dialect, q):
    ext = "cypher" if dialect == "cypher" else "sql"
    p = os.path.join(HERE, dialect, f"{q}.{ext}")
    if not os.path.exists(p):
        return None
    text = open(p).read()
    if dialect != "cypher":
        # duckpgq's parser hook rejects SQL comments ("syntax error at or near '-'")
        text = "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("--"))
    return text


def pct(xs, p):
    xs = sorted(xs)
    return xs[max(0, math.ceil(p * len(xs)) - 1)]


class Duck:
    def __init__(self, db, mem):
        # read-write: duckpgq refuses GRAPH_TABLE on a read-only connection (nothing is written)
        self.con = duckdb.connect(db, config={"memory_limit": mem})
        self.con.execute("LOAD duckpgq")
        self.version = self.con.execute("SELECT version()").fetchone()[0]
        self.pgq = self.con.execute(
            "SELECT extension_version FROM duckdb_extensions() WHERE extension_name='duckpgq'").fetchone()[0]
        self.threads = self.con.execute("SELECT current_setting('threads')").fetchone()[0]
        self.tables = {r[0] for r in self.con.execute("SELECT table_name FROM duckdb_tables()").fetchall()}

    def run(self, sql, timeout):
        t = threading.Timer(timeout, self.con.interrupt)
        t.start()
        try:
            t0 = time.perf_counter()
            rows = self.con.execute(sql).fetchall()
            return (time.perf_counter() - t0) * 1e3, rows, None
        finally:
            t.cancel()

    def count(self, table):
        if table not in self.tables:
            return None
        return self.con.execute(f"SELECT count(*) FROM {table}").fetchone()[0]


class Neo:
    def __init__(self):
        from neo4j import GraphDatabase
        self.drv = GraphDatabase.driver("bolt://127.0.0.1:7687", auth=None)
        self.sess = self.drv.session(database="neo4j")
        r = self.sess.run("CALL dbms.components() YIELD name, versions, edition RETURN *").data()[0]
        self.version = f"{r['name']} {r['versions'][0]} {r['edition']}"

    def plan(self, cypher, params):
        """Operator chain of the EXPLAIN plan, root first (records which index the planner chose)."""
        def walk(p):
            d = str(p["args"].get("Details", ""))
            out = [p["operatorType"].split("@")[0] + (f"[{d[:80]}]" if "INDEX" in d else "")]
            for c in p.get("children", []):
                out += walk(c)
            return out
        summ = self.sess.run("EXPLAIN " + cypher, params).consume()
        return {"runtime": summ.plan["args"].get("runtime"), "operators": walk(summ.plan)}

    def counts(self):
        labels = [r["label"] for r in self.sess.run("CALL db.labels() YIELD label RETURN label")]
        n = {l: self.sess.run(f"MATCH (n:`{l}`) RETURN count(n) AS c").single()["c"] for l in labels}
        e = {r["t"]: r["c"] for r in self.sess.run("MATCH ()-[r]->() RETURN type(r) AS t, count(*) AS c")}
        return n, e

    def settings(self):
        rows = self.sess.run("SHOW SETTINGS YIELD name, value WHERE name IN "
                             "['server.memory.heap.initial_size','server.memory.heap.max_size',"
                             "'server.memory.pagecache.size'] RETURN name, value").data()
        idx = self.sess.run("SHOW INDEXES YIELD name, type, labelsOrTypes, properties, state "
                            "WHERE type <> 'LOOKUP' RETURN name, type, labelsOrTypes, properties, state").data()
        return {"effective_settings": {r["name"]: r["value"] for r in rows}, "index_list": idx}

    def run(self, cypher, params, timeout):
        from neo4j import Query
        t0 = time.perf_counter()
        res = self.sess.run(Query(cypher, timeout=timeout), params)
        rows = [tuple(r.values()) for r in res]
        s = res.consume()
        wall = (time.perf_counter() - t0) * 1e3
        return wall, rows, (s.result_available_after or 0) + (s.result_consumed_after or 0)


def sql_fill(text, seed, bbox):
    if seed is not None:
        assert UUID.match(seed), seed
        text = text.replace("{seed}", seed)
    return text.format(minx=bbox[0], miny=bbox[1], maxx=bbox[2], maxy=bbox[3]) if "{minx}" in text else text


# ---------- reference expansion (frontier) ----------
def ref_expand(duck, q, seed, bbox):
    c = duck.con
    if q == "C1":
        rows = c.execute(sql_fill(read("sql", "C1"), None, bbox)).fetchall()
        return {r[0] for r in rows}, [len(rows)]
    if q == "C3":
        kh = c.execute("SELECT DISTINCT tgt FROM e_keyholder").fetchall()
        rows = c.execute("SELECT b.tgt, count(DISTINCT a.tgt) FROM (SELECT DISTINCT tgt FROM e_keyholder) a(tgt) "
                         "JOIN e_member_of b ON b.src = a.tgt GROUP BY b.tgt").fetchall()
        return {(r[0], r[1]) for r in rows}, [len(kh), len(rows)]

    def step(front, pred, d):
        if not front:
            return set()
        preds = [f"e_{p}" for _, p in INTO_BUILDING] if pred == "*building" else [f"e_{pred}"]
        a, b = ("src", "tgt") if d == "f" else ("tgt", "src")
        out = set()
        for t in preds:
            out |= {r[0] for r in c.execute(
                f"SELECT DISTINCT {b} FROM {t} WHERE {a} IN (SELECT unnest(?::VARCHAR[]))", [sorted(front)]).fetchall()}
        return out

    plan = PLANS[q]
    if plan[0] == "path":
        front, fr = {seed}, []
        if q == "F2":
            front = {r[0] for r in c.execute(
                "SELECT id FROM n_Building WHERE lng >= ? AND lng <= ? AND lat >= ? AND lat <= ?",
                [bbox[0], bbox[2], bbox[1], bbox[3]]).fetchall()}
            fr.append(len(front))
        for i, (p, d) in enumerate(plan[1]):
            front = step(front, p, d)
            if q == "Q6" and i == 3 and front:
                front = {r[0] for r in c.execute(
                    "SELECT id FROM n_Building WHERE role='Shelter' AND id IN (SELECT unnest(?::VARCHAR[]))",
                    [sorted(front)]).fetchall()}
            if q in EXCLUDE_SEED and i == len(plan[1]) - 1:
                front = front - {seed}
            fr.append(len(front))
        ans = front
    else:
        _, p, depth = plan
        seen, front, fr = {seed}, {seed}, []  # SPEC: first reached, deduped against depth 0
        for _ in range(depth):
            front = step(front, p, "f") - seen
            seen |= front
            fr.append(len(front))
            if not front:
                break
        ans = seen - {seed}
        if q in ROOT_ONLY:  # keep ancestors with no outgoing edge of that predicate
            has_out = {r[0] for r in c.execute(
                f"SELECT DISTINCT src FROM e_{p} WHERE src IN (SELECT unnest(?::VARCHAR[]))", [sorted(ans)]).fetchall()}
            ans = ans - has_out
    if q in EXCLUDE_SEED:
        ans = ans - {seed}
    return ans, fr


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", required=True)
    ap.add_argument("--duckdb", required=True)
    ap.add_argument("--scale", required=True)
    ap.add_argument("--systems", default="neo4j,duckpgq,duckdb-sql")
    ap.add_argument("--queries", default=",".join(QUERIES))
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--bbox")
    ap.add_argument("--timeout", type=float, default=120.0)
    ap.add_argument("--duck-mem", default="8GB")
    ap.add_argument("--out", default=os.path.join(HERE, "..", "results"))
    ap.add_argument("--merge", action="store_true")
    ap.add_argument("--check-only", action="store_true",
                    help="run the corpus guard, the frontier.json check and the reference expansion, then exit")
    a = ap.parse_args()

    seeds = json.load(open(os.path.join(a.corpus, "seeds.json")))
    params_p = os.path.join(a.corpus, "params.json")
    params = json.load(open(params_p)) if os.path.exists(params_p) else {}
    bbox = [float(x) for x in a.bbox.split(",")] if a.bbox else params.get("C1_bbox")
    c1_expected = None
    if not bbox and isinstance(params.get("C1"), dict):  # WP0.1 generator's params.json
        b = params["C1"]["bbox"]
        bbox = [b["min_lng"], b["min_lat"], b["max_lng"], b["max_lat"]]
        c1_expected = params["C1"].get("expected_rows")
    systems = a.systems.split(",")
    queries = a.queries.split(",")
    if "C1" in queries and not bbox:
        sys.exit("C1 needs a bbox: --bbox, seeds.json C1_bbox or params.json C1_bbox")

    duck = Duck(a.duckdb, a.duck_mem)
    import glob
    into_b = {tuple(os.path.basename(f)[7:-4].split("__")[:2])
              for f in glob.glob(os.path.join(a.corpus, "csv", "edges__*__*__Building.csv"))}
    if into_b and into_b != INTO_BUILDING:
        sys.exit(f"predicates into Building {sorted(into_b)} != SPEC {sorted(INTO_BUILDING)}: update C2 queries")
    stats_p = os.path.join(a.corpus, "stats.json")
    if not os.path.exists(stats_p):
        sys.exit(f"{stats_p} missing: refusing to run without a corpus to check the load against")
    stats_raw = open(stats_p, "rb").read()
    stats = json.loads(stats_raw)
    seeds_raw = open(os.path.join(a.corpus, "seeds.json"), "rb").read()
    fingerprint = hashlib.sha256(stats_raw + seeds_raw).hexdigest()
    fingerprint_sha1 = hashlib.sha1(stats_raw + seeds_raw).hexdigest()
    ready = os.path.join(a.corpus, "READY")
    if os.path.exists(ready) and open(ready).read().strip() not in ("", fingerprint):
        sys.exit(f"CORPUS GUARD: READY fingerprint does not match stats.json+seeds.json ({fingerprint[:12]})")
    scale_edges = stats["edges_total"]
    want_n = dict(stats["resources"])
    want_e = {k.split("__")[2]: v for k, v in stats["edges"].items()}
    got_n = {m: duck.count(f"n_{m}") for m in want_n}
    got_e = {p: duck.count(f"e_{p}") for p in want_e}
    bad = [f"duckdb {k}: db {got.get(k)} != stats {v}" for want, got in ((want_n, got_n), (want_e, got_e))
           for k, v in want.items() if got.get(k) != v]
    if sum(want_e.values()) != scale_edges:
        bad.append(f"stats.json edges sum {sum(want_e.values())} != edges_total {scale_edges}")
    neo = Neo() if "neo4j" in systems else None
    if neo:
        sys.path.insert(0, HERE)
        from neo4j_ctl import CONFIG as NEO_CONFIG
        nn, ne = neo.counts()
        bad += [f"neo4j :{k}: db {nn.get(k)} != stats {v}" for k, v in want_n.items() if nn.get(k) != v]
        bad += [f"neo4j [:{k}]: db {ne.get(k)} != stats {v}" for k, v in want_e.items() if ne.get(k) != v]
        neo_cfg = dict(NEO_CONFIG, **neo.settings())
    if bad:
        sys.exit("CORPUS GUARD: loaded databases do not match stats.json; reload them.\n  " + "\n  ".join(bad[:30]))
    print(f"corpus guard OK: {sum(want_n.values())} nodes, {scale_edges} edges, fingerprint {fingerprint[:12]}")

    # Jobs: (label, base query, seed list, bbox). F1/F2 expand to one job per frontier.json bucket.
    frontier, fr_p = None, os.path.join(a.corpus, "frontier.json")
    if any(q.split("@")[0] in FRONTIER for q in queries):
        if not os.path.exists(fr_p):
            print(f"F1/F2 skipped: no {fr_p}")
        else:
            frontier = json.load(open(fr_p))
            if frontier.get("corpus_fingerprint") != fingerprint:
                sys.exit(f"CORPUS GUARD: frontier.json corpus_fingerprint {str(frontier.get('corpus_fingerprint'))[:12]} "
                         f"!= corpus {fingerprint[:12]}; regenerate it with frontier_seeds.py")
    jobs = []
    for q in queries:
        base, _, only = q.partition("@")
        if base not in FRONTIER:
            jobs.append((q, q, [None] if q in SEEDLESS else seeds[q], bbox))
            continue
        if frontier is None:
            continue
        bk = [b for b in frontier[base]["buckets"] if not only or b["bucket"] == only]
        if only and not bk:
            sys.exit(f"{q}: no such bucket in frontier.json")
        for b in bk:
            if base == "F1":
                jobs.append((f"F1@{b['bucket']}", "F1", b["seeds"], None))
            else:
                bb = b["bbox"]
                jobs.append((f"F2@{b['bucket']}", "F2", [None],
                             [bb["min_lng"], bb["min_lat"], bb["max_lng"], bb["max_lat"]]))

    # Reference answers + frontiers
    ref = {}
    for label, base, sl, jb in jobs:
        for s in sl:
            ref[(label, s)] = ref_expand(duck, base, s, jb)
    if frontier:
        for label, base, sl, jb in jobs:
            if base == "F1":
                b = next(x for x in frontier["F1"]["buckets"] if label == f"F1@{x['bucket']}")
                got = [ref[(label, s)][1][0] for s in sl]
                if got != b["first_hop"]:
                    sys.exit(f"{label}: member counts {got} != frontier.json first_hop {b['first_hop']}")
            elif base == "F2":
                b = next(x for x in frontier["F2"]["buckets"] if label == f"F2@{x['bucket']}")
                if ref[(label, None)][1][0] != b["buildings"]:
                    sys.exit(f"{label}: {ref[(label, None)][1][0]} buildings in bbox != frontier.json {b['buildings']}")
        print("frontier.json OK: fingerprint matches; F1 member counts and F2 building counts match the loaded DB")
    if "C1" in queries and c1_expected is not None:
        n = len(ref[("C1", None)][0])
        print(f"C1 bbox {bbox}: {n} rows (generator expected_rows {c1_expected})"
              + ("" if n == c1_expected else "  <-- MISMATCH"))
    if "Q1" in queries:
        cyc = sum(1 for s in seeds["Q1"] if duck.con.execute(read("sql", "Q1").replace(
            "WHERE id <> '{seed}'", "WHERE id = '{seed}'").replace("{seed}", s)).fetchall())
        print(f"Q1: {cyc}/{len(seeds['Q1'])} seeds lie on a see_also cycle of length <= 4 "
              "(only these differ between seed-included and seed-excluded semantics)")

    if a.check_only:
        print(f"check-only: guard passed for {','.join(systems)}; reference built for {len(jobs)} jobs; no timings run")
        return

    out = {k: [] for k in ("neo4j", "duckpgq", "duckdb-sql")}
    mism = []
    for system in systems:
        for label, q, sl, jb in jobs:
            text = read(DIALECT[system], q)
            if text is None:
                print(f"{system} {q}: no query file", file=sys.stderr)
                continue
            seedless = q in SEEDLESS
            reps = 20 if seedless else a.runs

            def nparams(s):
                if q in BBOXED:
                    return dict(zip(["minx", "miny", "maxx", "maxy"], jb))
                return {"seed": s} if s else {}

            def once(s):
                if system == "neo4j":
                    return neo.run(text, nparams(s), a.timeout)
                return duck.run(sql_fill(text, s, jb), a.timeout)

            def is_timeout(msg):
                return "nterrupt" in msg or "imeout" in msg or "terminated" in msg

            def measure(check):
                """Global warm-up pass, then per seed 1 warm-up (answer checked) + timed runs."""
                times, server, rows_n, fronts, timeouts, errors, dead = [], [], [], [], 0, [], {}
                # global warm-up so JIT / plan-cache / buffer warm-up is not charged to early seeds;
                # a seed whose warm-up fails or times out is not retried
                for s in sl * (3 if seedless else 1):
                    if s in dead:
                        continue
                    try:
                        once(s)
                    except Exception as e:
                        dead[s] = str(e).splitlines()[0][:200]
                for s in sl:
                    ans_ref, fr = ref[(label, s)]
                    per = []
                    try:
                        if s in dead:
                            raise RuntimeError(dead[s])
                        for i in range(1 + reps):
                            ms, rows, srv = once(s)
                            if i == 0:
                                if check:
                                    got = {tuple(r) if len(r) > 1 else r[0] for r in rows}
                                    if len(got) != len(rows):
                                        errors.append(f"{s}: duplicate rows ({len(rows)} vs {len(got)} distinct)")
                                    if got != ans_ref:
                                        mism.append((system, label, s, len(got), len(ans_ref)))
                                rows_n.append(len(rows))
                                continue
                            per.append(ms)
                            if srv is not None:
                                server.append(srv)
                    except Exception as e:  # timeout / engine error
                        msg = str(e).splitlines()[0][:200]
                        if is_timeout(msg):
                            timeouts += 1
                        errors.append(f"{s}: {msg}")
                        continue
                    if seedless:
                        times.extend(per)
                    else:
                        times.append(statistics.median(per))
                    fronts.append(fr)
                return times, server, rows_n, fronts, timeouts, errors

            times, server, rows_n, fronts, timeouts, errors = measure(True)
            if not fronts:  # every seed failed: still report the reference frontier
                fronts = [ref[(label, s)][1] for s in sl]
            nf = max((len(f) for f in fronts), default=0)
            hop_fr = [statistics.median([f[i] if i < len(f) else 0 for f in fronts]) for i in range(nf)]
            ver = neo.version if system == "neo4j" else f"DuckDB {duck.version} + duckpgq {duck.pgq}"
            notes = [NOTES.get(("*", q), ""), NOTES.get((system, q), ""), asymmetry(system, q, duck.threads)]
            if timeouts:
                notes.append(f"TIMEOUT: {timeouts} of {len(sl)} seed(s) hit the {a.timeout:.0f}s timeout and are excluded")
            if errors:
                notes.append("errors: " + "; ".join(errors[:3]))
            rec = {
                "system": system, "version": ver, "scale_edges": scale_edges, "query": label,
                "seeds": 0 if seedless else len(sl),
                "p50_ms": round(pct(times, 0.5), 3) if times else None,
                "p95_ms": round(pct(times, 0.95), 3) if times else None,
                "rows_out_p50": statistics.median(rows_n) if rows_n else None,
                "hop_frontier_p50": hop_fr, "warm": True,
                "notes": " | ".join(n for n in notes if n),
                "corpus_fingerprint": fingerprint,
                "corpus_fingerprint_sha1": fingerprint_sha1,
            }
            if timeouts:
                rec["timed_out_seeds"] = timeouts
                rec["timeout_s"] = a.timeout
            if system == "neo4j":
                rec["server_p50_ms"] = round(pct(server, 0.5), 3) if server else None
                rec["config"] = neo_cfg
                rec["plan"] = neo.plan(text, nparams(sl[0]))
            else:
                rec["config"] = {"memory_limit": a.duck_mem, "threads": duck.threads,
                                 "indexes": "ART on every e_<pred>(src) and (tgt), PRIMARY KEY on n_<Model>(id), ART on n_Building(role)",
                                 "client": "duckdb python package (same engine build as the CLI), in-process"}
            if system == "duckdb-sql" and q in FRONTIER:
                # like-for-like with Neo4j Community's one thread per query
                duck.con.execute("SET threads = 1")
                try:
                    t1, _, _, _, to1, _ = measure(False)
                finally:
                    duck.con.execute(f"SET threads = {int(duck.threads)}")
                rec["threads1_p50_ms"] = round(pct(t1, 0.5), 3) if t1 else None
                rec["threads1_p95_ms"] = round(pct(t1, 0.95), 3) if t1 else None
                rec["notes"] += (" | threads1_p50_ms/threads1_p95_ms: same protocol after SET threads=1"
                                 + (f" ({to1} seed(s) timed out)" if to1 else ""))
            rec["timed_runs_per_seed"] = reps
            print(json.dumps({k: rec[k] for k in ("system", "query", "p50_ms", "p95_ms", "rows_out_p50", "hop_frontier_p50")
                              } | ({"threads1_p50_ms": rec["threads1_p50_ms"]} if "threads1_p50_ms" in rec else {})
                             | ({"timed_out_seeds": timeouts} if timeouts else {})),
                  flush=True)
            out[system].append(rec)

    os.makedirs(a.out, exist_ok=True)
    for k, recs in out.items():
        if recs:
            p = os.path.join(a.out, f"{k}-{a.scale}.json")
            if a.merge and os.path.exists(p):
                old = json.load(open(p))
                if any(r.get("corpus_fingerprint") != fingerprint for r in old):
                    sys.exit(f"--merge refused: {p} holds records from another corpus")
                ran = {r["query"] for r in recs}
                recs = [r for r in old if r["query"] not in ran] + recs
            json.dump(recs, open(p, "w"), indent=1)
            print("wrote", p)
    nerr = sum(r["notes"].count("errors:") for v in out.values() for r in v)
    if nerr:
        print(f"{nerr} query/system cells had errors (see notes)")
    if mism:
        print(f"ANSWER MISMATCHES vs reference ({len(mism)}):")
        for m in mism[:40]:
            print("  ", m)
    else:
        print("all answers identical to the hop-by-hop reference")


if __name__ == "__main__":
    main()

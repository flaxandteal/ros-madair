#!/usr/bin/env python3
"""Show exactly what httpfs sends for one query, classified against the commitment.
usage: inspect_requests.py <1M|10M> <query> [seed_index] [extra SET statements ;-separated]"""
import bisect, json, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import duckdb
import common as C

scale, q = sys.argv[1], sys.argv[2]
si = int(sys.argv[3]) if len(sys.argv) > 3 else 0
extra = sys.argv[4].split(";") if len(sys.argv) > 4 else []
corpus = f"{C.SPIKE}/snap/{scale}"; head = f"{corpus}/head"   # private snapshot
names = C.file_names(head)
queries, _ = C.load_queries(corpus)
label, sql = queries[q][si]
commit = json.load(open(f"{C.SPIKE}/out/commit-{scale}.col.json"))["files"]
logp = f"{C.SPIKE}/out/inspect-{scale}-{q}.jsonl"
origin, port = C.start_origin(head, logp)
try:
    tail = C.LogTail(logp)
    con = duckdb.connect(); con.execute(f"SET threads={C.THREADS}"); con.execute("LOAD httpfs")
    for s in extra:
        if s.strip(): con.execute(s)
    def show(phase):
        recs = tail.take()
        print(f"--- {phase}: {C.summarise(recs)}")
        for r in recs:
            f = commit[r["path"].lstrip("/")]
            short = r["path"].lstrip("/").replace("a00000-0000-4000-8000-000000000000.parquet", "")
            if r["method"] == "HEAD" or not r["range"]:
                print(f"  {r['method']:4} {short:14} {r['range']} -> {r['status']}"); continue
            a, b = r["range"][6:].split("-"); a = int(a); b = int(b) if b else f["size"] - 1
            offs = [s[0] for s in f["segments"]]
            i0 = bisect.bisect_right(offs, a) - 1; i1 = bisect.bisect_right(offs, b) - 1
            segs = f["segments"][i0:i1 + 1]
            kinds = {}
            for s in segs: kinds[s[3]] = kinds.get(s[3], 0) + 1
            exact = (segs[0][0] == a and segs[-1][0] + segs[-1][1] - 1 == b)
            segbytes = sum(s[1] for s in segs)
            print(f"  GET  {short:14} {r['range']:28} len={b-a+1:>8} size={f['size']:>9} "
                  f"segs={kinds} seg_bytes={segbytes} {'ALIGNED' if exact else 'partial'}"
                  f"{' rg=%s' % sorted({s[4] for s in segs if s[4] >= 0}) if len(segs) < 12 else ''}")
    for s in C.view_sql(names, port): con.execute(s)
    show("open (CREATE VIEW x6)")
    rows = con.execute(sql).fetchall(); show(f"cold query {q} seed {label} rows={len(rows)}")
    con.execute(sql).fetchall(); show("warm query (same connection)")
finally:
    C.stop(origin)

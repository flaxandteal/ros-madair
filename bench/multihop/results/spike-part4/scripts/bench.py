#!/usr/bin/env python3
"""Spike Part 4 benchmark: plain httpfs vs verifying proxy (column-chunk and row-group).

usage: bench.py <1M|10M> [--only Q3,C2] [--seeds N]

Per (query, seed, mode):
  cold   = fresh DuckDB instance, proxy cache emptied; split into open (LOAD httpfs +
           CREATE VIEW x6) and query phases
  warm   = same connection, same query again (DuckDB's own caches warm)
  fresh  = new DuckDB instance, proxy cache kept (proxy modes only): what a second
           reader process sharing the verified cache would cost
Writes out/bench-<scale>.json and keeps out/origin-<scale>.jsonl, out/proxy-<scale>-<gran>.jsonl.
"""
import json
import sys
import time

import duckdb

import os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # -I drops the script dir
import common as C


GRANS = ("col", "rg", "colt")


def run_phase(con, sql):
    t0 = time.perf_counter()
    rows = con.execute(sql).fetchall()
    return time.perf_counter() - t0, rows


def open_con(names, port):
    t0 = time.perf_counter()
    con = duckdb.connect()
    con.execute(f"SET threads={C.THREADS}")
    con.execute("LOAD httpfs")
    for s in C.view_sql(names, port):
        con.execute(s)
    return con, time.perf_counter() - t0


def main():
    import signal
    signal.signal(signal.SIGTERM, lambda *a: sys.exit(143))   # so `finally` stops the servers
    scale = sys.argv[1]
    only = None
    nseeds = 5
    for i, a in enumerate(sys.argv):
        if a == "--only":
            only = sys.argv[i + 1].split(",")
        if a == "--seeds":
            nseeds = int(sys.argv[i + 1])
    corpus = f"{C.SPIKE}/snap/{scale}"   # private snapshot: the shared heads were regenerated mid-spike
    head = f"{corpus}/head"
    names = C.file_names(head)
    queries, params = C.load_queries(corpus)
    out = f"{C.SPIKE}/out"
    procs = []
    results = []
    try:
        origin, oport = C.start_origin(head, f"{out}/origin-{scale}.jsonl")
        procs.append(origin)
        ports = {"base": oport}
        for gran in GRANS:
            p, port = C.start_proxy(oport, f"{out}/commit-{scale}.{gran}.json",
                                    f"{out}/proxy-{scale}-{gran}.jsonl")
            procs.append(p)
            ports[gran] = port
        otail = C.LogTail(f"{out}/origin-{scale}.jsonl")
        ptail = {g: C.LogTail(f"{out}/proxy-{scale}-{g}.jsonl") for g in GRANS}
        settings = duckdb.connect().execute(
            "SELECT name, value FROM duckdb_settings() WHERE name IN "
            "('enable_external_file_cache','parquet_metadata_cache','enable_http_metadata_cache',"
            "'http_keep_alive','force_download','prefetch_all_parquet_files',"
            "'enable_object_cache','disable_parquet_prefetching','validate_external_file_cache')").fetchall()
        for q, runs in queries.items():
            if only and q not in only:
                continue
            for label, sql in runs[:nseeds]:
                digests = {}
                for mode in ("base",) + GRANS:
                    port = ports[mode]
                    rec = {"scale": scale, "query": q, "seed": label, "mode": mode}
                    if mode != "base":
                        C.http_json(port, "/__reset")
                        ptail[mode].take()
                    otail.take()
                    # ---- cold
                    con, t_open = open_con(names, port)
                    rec["open_s"] = t_open
                    rec["open_origin"] = C.summarise(otail.take())
                    if mode != "base":
                        rec["open_client"] = C.summarise(ptail[mode].take())
                        rec["open_proxy"] = C.http_json(port, "/__stats")
                    t, rows = run_phase(con, sql)
                    rec["cold_s"] = t
                    rec["cold_origin"] = C.summarise(otail.take())
                    if mode != "base":
                        rec["cold_client"] = C.summarise(ptail[mode].take())
                        rec["cold_proxy"] = C.http_json(port, "/__stats")  # cumulative incl. open
                    d = C.answer_digest(rows)
                    # ---- warm (same connection)
                    t, rows2 = run_phase(con, sql)
                    rec["warm_s"] = t
                    rec["warm_origin"] = C.summarise(otail.take())
                    if mode != "base":
                        rec["warm_client"] = C.summarise(ptail[mode].take())
                    assert C.answer_digest(rows2) == d
                    con.close()
                    # ---- fresh DuckDB over a warm verified cache
                    if mode != "base":
                        con, t_open = open_con(names, port)
                        t, rows3 = run_phase(con, sql)
                        rec["fresh_open_s"], rec["fresh_s"] = t_open, t
                        rec["fresh_origin"] = C.summarise(otail.take())
                        rec["fresh_client"] = C.summarise(ptail[mode].take())
                        assert C.answer_digest(rows3) == d
                        con.close()
                    rec["rows"], rec["digest"] = d
                    digests[mode] = d
                    results.append(rec)
                same = len(set(digests.values())) == 1
                for r in results[-(1 + len(GRANS)):]:
                    r["answers_identical"] = same
                b, c, g = results[-(1 + len(GRANS)):][:3]
                print(f"{scale} {q} {label[-12:]:>12} rows={b['rows']:>6} same={same} | "
                      f"base {b['open_origin']['requests']+b['cold_origin']['requests']:>4}rq "
                      f"{b['open_origin']['bytes']+b['cold_origin']['bytes']:>9}B {b['open_s']+b['cold_s']:.3f}s | "
                      f"col {c['open_origin']['requests']+c['cold_origin']['requests']:>4}rq "
                      f"{c['open_origin']['bytes']+c['cold_origin']['bytes']:>9}B {c['open_s']+c['cold_s']:.3f}s "
                      f"hash {c['cold_proxy']['hash_s']*1000:.1f}ms | "
                      f"rg {g['open_origin']['requests']+g['cold_origin']['requests']:>4}rq "
                      f"{g['open_origin']['bytes']+g['cold_origin']['bytes']:>9}B {g['open_s']+g['cold_s']:.3f}s",
                      flush=True)
                if q == "C1" and "expected_rows" in params.get("C1", {}):
                    print("   C1 expected_rows", params["C1"]["expected_rows"], "got", b["rows"])
    finally:
        C.stop(*procs)
    suffix = "" if not only else "-partial"
    with open(f"{out}/bench-{scale}{suffix}.json", "w") as fh:
        json.dump({"scale": scale, "threads": C.THREADS, "duckdb": duckdb.__version__,
                   "settings": settings, "results": results}, fh, indent=1)
    print("wrote", f"{out}/bench-{scale}{suffix}.json")


if __name__ == "__main__":
    main()

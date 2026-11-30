#!/usr/bin/env python3
"""Tabulate out/bench-<scale>.json (medians over seeds). usage: summarise.py 1M 10M"""
import json, os, statistics as st, sys
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "out")
med = st.median
for scale in sys.argv[1:]:
    d = json.load(open(f"{OUT}/bench-{scale}.json"))
    R = d["results"]
    qs = []
    for r in R:
        if r["query"] not in qs: qs.append(r["query"])
    print(f"\n## {scale}  (DuckDB {d['duckdb']}, threads={d['threads']}; medians over seeds; "
          f"cold = open + first query on a fresh DuckDB instance and an empty proxy cache)")
    print("| query | seeds | same | base req | base bytes | col req | col bytes | col bytes x | col req x | rg req | rg bytes | rg bytes x | "
          "base cold ms | col cold ms | rg cold ms | col hash ms | rg hash ms | base warm ms | col warm ms | col fresh ms |")
    print("|" + "---|" * 20)
    tot = {}
    for q in qs:
        row = {}
        for mode in ("base", "col", "rg"):
            rs = [r for r in R if r["query"] == q and r["mode"] == mode]
            row[mode] = dict(
                n=len(rs), same=all(r["answers_identical"] for r in rs),
                req=med(r["open_origin"]["requests"] + r["cold_origin"]["requests"] for r in rs),
                byt=med(r["open_origin"]["bytes"] + r["cold_origin"]["bytes"] for r in rs),
                hdr=med(r["open_origin"]["header_bytes"] + r["cold_origin"]["header_bytes"] for r in rs),
                cold=med((r["open_s"] + r["cold_s"]) * 1e3 for r in rs),
                q=med(r["cold_s"] * 1e3 for r in rs),
                warm=med(r["warm_s"] * 1e3 for r in rs),
                warm_req=med(r["warm_origin"]["requests"] for r in rs),
                warm_byt=med(r["warm_origin"]["bytes"] for r in rs),
                hash=med(r["cold_proxy"]["hash_s"] * 1e3 for r in rs) if mode != "base" else 0,
                fresh=med((r["fresh_open_s"] + r["fresh_s"]) * 1e3 for r in rs) if mode != "base" else 0,
                fresh_req=med(r["fresh_origin"]["requests"] for r in rs) if mode != "base" else 0,
                rowsum_ratio=[(r["open_origin"]["bytes"] + r["cold_origin"]["bytes"]) for r in rs])
        b, c, g = row["base"], row["col"], row["rg"]
        tot[q] = row
        print(f"| {q} | {b['n']} | {b['same'] and c['same'] and g['same']} | {b['req']:.0f} | {b['byt']:.0f} | "
              f"{c['req']:.0f} | {c['byt']:.0f} | {c['byt']/b['byt']:.2f} | {c['req']/b['req']:.2f} | "
              f"{g['req']:.0f} | {g['byt']:.0f} | {g['byt']/b['byt']:.2f} | "
              f"{b['cold']:.0f} | {c['cold']:.0f} | {g['cold']:.0f} | {c['hash']:.1f} | {g['hash']:.1f} | "
              f"{b['warm']:.1f} | {c['warm']:.1f} | {c['fresh']:.0f} |")
    print("\nwarm (same connection) origin traffic, median: " + "; ".join(
        f"{q}: base {tot[q]['base']['warm_req']:.0f}rq/{tot[q]['base']['warm_byt']:.0f}B, "
        f"col {tot[q]['col']['warm_req']:.0f}rq/{tot[q]['col']['warm_byt']:.0f}B, rg {tot[q]['rg']['warm_req']:.0f}rq/{tot[q]['rg']['warm_byt']:.0f}B" for q in qs))
    print("fresh DuckDB over warm proxy cache, origin requests (median): " + "; ".join(
        f"{q}: col {tot[q]['col']['fresh_req']:.0f}, rg {tot[q]['rg']['fresh_req']:.0f}" for q in qs))
    print("query-phase only cold ms (base/col/rg): " + "; ".join(
        f"{q}: {tot[q]['base']['q']:.0f}/{tot[q]['col']['q']:.0f}/{tot[q]['rg']['q']:.0f}" for q in qs))
    # per-run ratio spread
    for mode in ("col", "rg", "colt"):
        ratios = []
        for r in R:
            if r["mode"] == mode:
                b = next(x for x in R if x["mode"] == "base" and x["query"] == r["query"] and x["seed"] == r["seed"])
                ratios.append((r["open_origin"]["bytes"] + r["cold_origin"]["bytes"]) / (b["open_origin"]["bytes"] + b["cold_origin"]["bytes"]))
        print(f"{mode} bytes ratio over all {len(ratios)} runs: min {min(ratios):.2f} median {med(ratios):.2f} max {max(ratios):.2f}")
    o = [r for r in R if r["mode"] == "base"][0]; c = [r for r in R if r["mode"] == "col"][0]; g = [r for r in R if r["mode"] == "rg"][0]
    print(f"open phase alone: base {o['open_origin']['requests']}rq/{o['open_origin']['bytes']}B {o['open_s']*1e3:.0f}ms; "
          f"col {c['open_origin']['requests']}rq/{c['open_origin']['bytes']}B {c['open_s']*1e3:.0f}ms; rg {g['open_origin']['requests']}rq/{g['open_origin']['bytes']}B {g['open_s']*1e3:.0f}ms")
    if any(r["mode"] == "colt" for r in R):
        parts = []
        for q in qs:
            rs = [r for r in R if r["query"] == q and r["mode"] == "colt"]
            byt = med(r["open_origin"]["bytes"] + r["cold_origin"]["bytes"] for r in rs)
            req = med(r["open_origin"]["requests"] + r["cold_origin"]["requests"] for r in rs)
            parts.append(f"{q}: {req:.0f}rq/{byt:.0f}B x{byt / tot[q]['base']['byt']:.2f}")
        print("colt (column chunk + cut at size-16384), cold origin traffic: " + "; ".join(parts))
    print("all answers identical:", all(r["answers_identical"] for r in R), "runs:", len(R))

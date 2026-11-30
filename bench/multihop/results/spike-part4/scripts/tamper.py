#!/usr/bin/env python3
"""Spike Part 4 tamper tests (1M head only).

The commitments (standing in for the signed manifest) come from the GENUINE head; the origin
serves a tampered directory (symlinks to the read-only originals, real copies only for the
files that are altered). For every case and every test query we record:

  expected  = does the query's clean-run segment set intersect the altered segments?
  proxy     = REFUSED (DuckDB error) | OK (answer identical to the clean answer) | WRONG
  baseline  = what plain httpfs does against the same tampered origin (no verification)

A case passes when proxy == REFUSED exactly for the expected-affected queries and OK for the
rest; WRONG must never appear. Writes out/tamper-1M.json.
usage: tamper.py [col|rg]
"""
import bisect
import hashlib
import json
import os
import shutil
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import duckdb

import common as C

SCALE = "1M"
HEAD = f"{C.SPIKE}/snap/{SCALE}/head"
TDIR = f"{C.SPIKE}/tamper"
SFX = "a00000-0000-4000-8000-000000000000.parquet"
E1, E2 = f"edges_03{SFX}", f"edges_02{SFX}"   # not the first file of a view: bind reads that one at open


def mkcase(name, altered):
    """altered: {filename: bytes}. Everything else is a symlink to the genuine file."""
    d = f"{TDIR}/{name}"
    if os.path.isdir(d):
        shutil.rmtree(d)
    os.makedirs(d)
    for n in os.listdir(HEAD):
        if n in altered:
            with open(f"{d}/{n}", "wb") as fh:
                fh.write(altered[n])
        else:
            os.symlink(f"{HEAD}/{n}", f"{d}/{n}")
    return d


def changed_segments(commit, directory):
    """(file, idx) of committed segments whose bytes differ in the served directory."""
    out = set()
    for n, f in commit.items():
        p = f"{directory}/{n}"
        if os.path.islink(p):
            continue
        data = open(p, "rb").read()
        for i, s in enumerate(f["segments"]):
            if hashlib.sha256(data[s[0]:s[0] + s[1]]).hexdigest() != s[2]:
                out.add((n, i))
    return out


def touched_segments(commit, recs):
    out = set()
    for r in recs:
        if r.get("method") != "GET" or "start" not in r:
            continue
        f = commit[r["path"]]
        offs = [s[0] for s in f["segments"]]
        for i in range(bisect.bisect_right(offs, r["start"]) - 1,
                       bisect.bisect_right(offs, r["end"])):
            out.add((r["path"], i))
    return out


def run(names, port, sql):
    con = duckdb.connect()
    try:
        con.execute(f"SET threads={C.THREADS}")
        con.execute("LOAD httpfs")
        con.execute("SET http_retries=0")
        for s in C.view_sql(names, port):
            con.execute(s)
        return ("OK", C.answer_digest(con.execute(sql).fetchall()), None)
    except Exception as e:  # noqa: BLE001 - any DuckDB error is a refusal
        return ("REFUSED", None, f"{type(e).__name__}: {str(e)[:160]}")
    finally:
        con.close()


def build_stale(clean_rows_q7, q7sql):
    """A fully valid edges_02 in which one row group is a different, also valid, version:
    two rows in one row group have their target_resource exchanged, the file is rewritten by
    DuckDB, and that row group's column-chunk bytes are transplanted into the genuine file.
    The genuine footer stays, so the result is 'current file, stale row group'."""
    src = f"{HEAD}/{E2}"
    work = f"{TDIR}/_stale_work"
    os.makedirs(work, exist_ok=True)
    con = duckdb.connect()
    con.execute("SET threads=1")
    con.execute("SET preserve_insertion_order=true")
    info = {}
    # can DuckDB reproduce the genuine bytes at all?
    con.execute(f"COPY (SELECT * FROM read_parquet('{src}')) TO '{work}/rewrite.parquet' "
                f"(FORMAT parquet, ROW_GROUP_SIZE 8192, COMPRESSION snappy)")
    genuine = open(src, "rb").read()
    info["plain_rewrite_byte_identical"] = open(f"{work}/rewrite.parquet", "rb").read() == genuine

    def chunks(path):
        return con.execute(
            "SELECT row_group_id, column_id, coalesce(dictionary_page_offset, data_page_offset), "
            "total_compressed_size, data_page_offset FROM parquet_metadata(?) "
            "ORDER BY 1, 2", [path]).fetchall()
    g = chunks(src)
    # a row that the clean Q7 answer depends on: last hop is src_node 02b00004 -> target
    answers = [r[0] for r in clean_rows_q7]
    cand = con.execute(
        f"SELECT file_row_number, target_resource FROM read_parquet('{src}', file_row_number=true) "
        f"WHERE src_node = '02b00004-0000-4000-8000-000000000000' AND target_resource IN "
        f"({','.join(repr(a) for a in answers)}) ORDER BY 1").fetchall()
    info["candidate_rows"] = len(cand)
    for rn, tgt in cand:
        rg = rn // 8192
        lo, hi = rg * 8192, (rg + 1) * 8192
        others = con.execute(
            f"SELECT file_row_number, target_resource FROM read_parquet('{src}', file_row_number=true) "
            f"WHERE file_row_number >= {lo} AND file_row_number < {hi} "
            f"AND target_resource <> '{tgt}' AND target_resource NOT IN ({','.join(repr(a) for a in answers)}) "
            f"AND src_resource <> (SELECT src_resource FROM read_parquet('{src}', file_row_number=true) "
            f"WHERE file_row_number = {rn}) ORDER BY abs(file_row_number - {rn}) LIMIT 40").fetchall()
        for rn2, tgt2 in others:
            con.execute(
                f"COPY (SELECT src_resource, src_node, src_nodegroup, src_tile, "
                f"CASE file_row_number WHEN {rn} THEN '{tgt2}' WHEN {rn2} THEN '{tgt}' "
                f"ELSE target_resource END AS target_resource "
                f"FROM read_parquet('{src}', file_row_number=true) ORDER BY file_row_number) "
                f"TO '{work}/mod.parquet' (FORMAT parquet, ROW_GROUP_SIZE 8192, COMPRESSION snappy)")
            m = chunks(f"{work}/mod.parquet")
            gk = [c for c in g if c[0] == rg]
            mk = [c for c in m if c[0] == rg]
            same_shape = len(gk) == len(mk) and all(
                a[3] == b[3] and a[4] - a[2] == b[4] - b[2] for a, b in zip(gk, mk))
            if not same_shape:
                continue
            mod = open(f"{work}/mod.parquet", "rb").read()
            hybrid = bytearray(genuine)
            diff = 0
            for a, b in zip(gk, mk):
                piece = mod[b[2]:b[2] + b[3]]
                if piece != genuine[a[2]:a[2] + a[3]]:
                    diff += 1
                hybrid[a[2]:a[2] + a[3]] = piece
            if diff == 0:
                continue
            # does plain DuckDB, reading this hybrid locally, return a different Q7 answer?
            with open(f"{work}/{E2}", "wb") as fh:
                fh.write(hybrid)
            c2 = duckdb.connect()
            for view, pre in C.VIEWS.items():
                fs = ", ".join(repr(f"{work}/{n}" if n == E2 else f"{HEAD}/{n}")
                               for n in C.file_names(HEAD) if n.startswith(pre))
                c2.execute(f"CREATE VIEW {view} AS SELECT * FROM read_parquet([{fs}])")
            got = c2.execute(q7sql).fetchall()
            c2.close()
            if C.answer_digest(got) == C.answer_digest(clean_rows_q7):
                continue
            info["q7_answer_clean"] = sorted(r[0] for r in clean_rows_q7)
            info["q7_answer_with_stale_row_group"] = sorted(r[0] for r in got)
            info.update(row_group=rg, swapped_rows=[rn, rn2], chunks_differing=diff,
                        bytes_differing=sum(1 for x, y in zip(hybrid, genuine) if x != y),
                        same_length=len(hybrid) == len(genuine))
            con.close()
            shutil.rmtree(work)
            return bytes(hybrid), info
    con.close()
    shutil.rmtree(work)
    return None, info


def main():
    gran = sys.argv[1] if len(sys.argv) > 1 else "col"
    names = C.file_names(HEAD)
    commit_path = f"{C.SPIKE}/out/commit-{SCALE}.{gran}.json"
    commit = json.load(open(commit_path))["files"]
    queries, _ = C.load_queries(f"{C.SPIKE}/snap/{SCALE}")
    tests = [(q, label, sql) for q, runs in queries.items() for label, sql in runs[:2]]
    os.makedirs(TDIR, exist_ok=True)
    out = {"granularity": gran, "cases": {}}
    procs = []
    try:
        # ---- clean run through the proxy: reference answers + segments touched per query
        o, oport = C.start_origin(HEAD, f"{C.SPIKE}/out/tamper-origin-clean.jsonl")
        p, pport = C.start_proxy(oport, commit_path, f"{C.SPIKE}/out/tamper-proxy-clean.jsonl")
        procs += [o, p]
        tail = C.LogTail(f"{C.SPIKE}/out/tamper-proxy-clean.jsonl")
        clean, touched, clean_rows = {}, {}, {}
        for q, label, sql in tests:
            C.http_json(pport, "/__reset")
            tail.take()
            st, dig, err = run(names, pport, sql)
            assert st == "OK", err
            clean[(q, label)] = dig
            touched[(q, label)] = touched_segments(commit, tail.take())
        con = duckdb.connect()
        con.execute("LOAD httpfs")
        for s in C.view_sql(names, oport):
            con.execute(s)
        q7 = next(t for t in tests if t[0] == "Q7")
        q7rows = con.execute(q7[2]).fetchall()
        con.close()
        C.stop(o, p)
        procs.clear()

        # ---- build the cases
        e2 = open(f"{HEAD}/{E2}", "rb").read()
        e1 = open(f"{HEAD}/{E1}", "rb").read()
        segs = commit[E2]["segments"]
        kind = "col" if gran == "col" else "rg"
        tq = touched[(q7[0], q7[1])]
        tgt_idx = max(i for (n, i) in tq if n == E2 and segs[i][3] == kind)
        tseg = segs[tgt_idx]
        cases = {}
        b = bytearray(e2)
        b[tseg[0] + tseg[1] // 2] ^= 0x01
        cases["1_flip_byte_in_column_chunk"] = (
            {E2: bytes(b)}, f"edges_02 rg {tseg[4]} col {tseg[5]} byte {tseg[0] + tseg[1] // 2} ^= 1")
        foot = segs[-1]
        b = bytearray(e2)
        b[foot[0] + foot[1] // 2] ^= 0x01
        cases["2_flip_byte_in_footer"] = ({E2: bytes(b)}, f"edges_02 footer byte {foot[0] + foot[1] // 2} ^= 1")
        cases["3a_truncate_tail_4096"] = ({E2: e2[:-4096]}, "edges_02 minus its last 4096 bytes")
        # truncation that keeps a syntactically valid file: drop the last row group's bytes
        # is not possible without a new footer, so also test 'cut in the middle + keep footer'
        mid = segs[len(segs) // 2]
        cases["3b_cut_one_segment_out"] = (
            {E2: e2[:mid[0]] + e2[mid[0] + mid[1]:]},
            f"edges_02 with segment {len(segs) // 2} ({mid[1]} bytes) removed, tail shifted down")
        cases["4_swap_two_files"] = ({E1: e2, E2: e1}, "edges_02 <-> edges_03 (both genuine, signed files)")
        stale, sinfo = build_stale(q7rows, q7[2])
        out["stale_construction"] = sinfo
        if stale is not None:
            cases["5_stale_row_group"] = (
                {E2: stale}, f"edges_02 genuine except row group {sinfo['row_group']} is a different valid "
                             f"version (rows {sinfo['swapped_rows']} exchange target_resource)")
        else:
            print("!! could not build a same-size stale row group", sinfo)

        # ---- run them
        for name, (altered, desc) in cases.items():
            d = mkcase(name, altered)
            changed = changed_segments(commit, d)
            o, oport = C.start_origin(d, f"{C.SPIKE}/out/tamper-origin-{name}.jsonl")
            p, pport = C.start_proxy(oport, commit_path, f"{C.SPIKE}/out/tamper-proxy-{name}-{gran}.jsonl")
            procs += [o, p]
            rows = []
            ok = True
            for q, label, sql in tests:
                expect = bool(touched[(q, label)] & changed)
                C.http_json(pport, "/__reset")
                st, dig, err = run(names, pport, sql)
                proxy = st if st == "REFUSED" else ("OK" if dig == clean[(q, label)] else "WRONG")
                st, dig, berr = run(names, oport, sql)
                base = ("ERROR" if st == "REFUSED" else
                        ("same answer" if dig == clean[(q, label)] else "DIFFERENT ANSWER, no error"))
                good = (proxy == "REFUSED") == expect and proxy != "WRONG"
                ok &= good
                rows.append({"query": q, "seed": label, "expected_affected": expect, "proxy": proxy,
                             "proxy_error": err, "baseline_no_proxy": base, "baseline_error": berr,
                             "as_expected": good})
            stats = C.http_json(pport, "/__stats")
            C.stop(o, p)
            procs.clear()
            out["cases"][name] = {"description": desc, "changed_segments": len(changed),
                                  "pass": ok, "queries": rows}
            aff = [f"{r['query']}/{r['seed'][-4:]}" for r in rows if r["proxy"] == "REFUSED"]
            okq = [f"{r['query']}/{r['seed'][-4:]}" for r in rows if r["proxy"] == "OK"]
            bad = [f"{r['query']}/{r['seed'][-4:]}" for r in rows if not r["as_expected"]]
            bsl = sorted({r["baseline_no_proxy"] for r in rows if r["expected_affected"]})
            print(f"[{gran}] {name}: {'PASS' if ok else 'FAIL'} | {desc}\n"
                  f"    refused: {aff}\n    ok: {okq}\n    unexpected: {bad}\n"
                  f"    plain httpfs on affected queries: {bsl}", flush=True)
            for r in rows:
                if r["proxy"] == "REFUSED":
                    print("    e.g. error:", r["proxy_error"])
                    break
    finally:
        C.stop(*procs)
    with open(f"{C.SPIKE}/out/tamper-{SCALE}-{gran}.json", "w") as fh:
        json.dump(out, fh, indent=1)
    print("wrote", f"{C.SPIKE}/out/tamper-{SCALE}-{gran}.json")


if __name__ == "__main__":
    main()

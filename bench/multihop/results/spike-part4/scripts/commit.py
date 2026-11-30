#!/usr/bin/env python3
"""Spike Part 4: compute sub-file commitments for every Parquet file in a head.

usage: commit.py <head_dir> <out_prefix>

Writes <out_prefix>.col.json  (per-column-chunk segments)
       <out_prefix>.rg.json   (per-row-group segments)
       <out_prefix>.stats.json (sizes, timings, layout observations)

Segment kinds: magic (leading PAR1), col (one column chunk), rg (one whole row group),
bloom (one bloom filter blob), gap (any other uncommitted-by-metadata bytes),
footer (thrift FileMetaData + 4-byte length + trailing PAR1).

Every file's segment list is checked to tile [0, file_size) exactly.
Merkle root: leaf = sha256(0x00 || u64le(off) || u64le(len) || seg_hash),
node = sha256(0x01 || left || right), odd node promoted; root is then bound to
the file size: sha256(0x02 || u64le(size) || u64le(nseg) || tree_root).
"""
import hashlib
import json
import os
import struct
import sys
import time

import duckdb


def merkle_root(size, segs):
    level = [hashlib.sha256(b"\x00" + struct.pack("<QQ", o, l) + bytes.fromhex(h)).digest()
             for (o, l, h, *_r) in segs]
    if not level:
        level = [hashlib.sha256(b"").digest()]
    while len(level) > 1:
        nxt = []
        for i in range(0, len(level) - 1, 2):
            nxt.append(hashlib.sha256(b"\x01" + level[i] + level[i + 1]).digest())
        if len(level) % 2:
            nxt.append(level[-1])
        level = nxt
    return hashlib.sha256(b"\x02" + struct.pack("<QQ", size, len(segs)) + level[0]).hexdigest()


def layout(con, path):
    """Return (size, raw pieces [(off,len,kind,rg,col)], observations)."""
    size = os.path.getsize(path)
    obs = {}
    with open(path, "rb") as fh:
        head = fh.read(4)
        fh.seek(size - 8)
        tail = fh.read(8)
    assert head == b"PAR1" and tail[4:] == b"PAR1", f"bad magic {path}"
    flen = struct.unpack("<I", tail[:4])[0]
    footer_off = size - 8 - flen
    rows = con.execute(
        "SELECT row_group_id, column_id, dictionary_page_offset, data_page_offset, "
        "index_page_offset, total_compressed_size, bloom_filter_offset, bloom_filter_length, "
        "file_offset, compression, encodings "
        "FROM parquet_metadata(?) ORDER BY row_group_id, column_id", [path]).fetchall()
    pieces = [(0, 4, "magic", -1, -1)]
    codecs, encs = set(), set()
    n_bloom_nolen = 0
    for rg, col, dpo, data_off, ipo, tcs, bfo, bfl, file_off, comp, enc in rows:
        start = data_off
        if dpo is not None and dpo > 0:
            start = min(start, dpo)
        if ipo is not None and ipo > 0:
            obs["index_page_offset_present"] = True
            start = min(start, ipo)
        pieces.append((start, tcs, "col", rg, col))
        codecs.add(comp)
        encs.add(enc)
        if bfo is not None and bfo > 0:
            if bfl is None or bfl <= 0:
                n_bloom_nolen += 1
            else:
                pieces.append((bfo, bfl, "bloom", rg, col))
        if file_off not in (0, None, start):
            obs["file_offset_differs_from_chunk_start"] = obs.get(
                "file_offset_differs_from_chunk_start", 0) + 1
    pieces.append((footer_off, flen + 8, "footer", -1, -1))
    pieces.sort()
    # fill gaps, assert no overlap
    out, pos = [], 0
    for p in pieces:
        assert p[0] >= pos, f"overlap in {path}: {p} starts before {pos}"
        if p[0] > pos:
            out.append((pos, p[0] - pos, "gap", -1, -1))
        out.append(p)
        pos = p[0] + p[1]
    assert pos == size, f"{path}: partition ends at {pos}, size {size}"
    obs["codecs"] = sorted(codecs)
    obs["encodings"] = sorted(encs)
    obs["bloom_without_length"] = n_bloom_nolen
    obs["n_gap"] = sum(1 for p in out if p[2] == "gap")
    obs["gap_bytes"] = sum(p[1] for p in out if p[2] == "gap")
    obs["n_bloom"] = sum(1 for p in out if p[2] == "bloom")
    obs["bloom_bytes"] = sum(p[1] for p in out if p[2] == "bloom")
    obs["footer_bytes"] = flen + 8
    obs["n_col"] = sum(1 for p in out if p[2] == "col")
    obs["n_rg"] = len({p[3] for p in out if p[2] == "col"})
    # are a row group's column chunks contiguous and in column order?
    contiguous = True
    last = {}
    for p in out:
        if p[2] == "col":
            if p[3] in last and last[p[3]] != p[0]:
                contiguous = False
            last[p[3]] = p[0] + p[1]
    obs["rg_chunks_contiguous"] = contiguous
    return size, out, obs


def to_rg(pieces):
    """Merge contiguous column chunks of one row group into one 'rg' piece; likewise
    merge contiguous bloom blobs of one row group into one 'bloom' piece."""
    out = []
    for p in pieces:
        if out and p[2] in ("col", "bloom") and out[-1][3] == p[3] and \
                out[-1][2] == ("rg" if p[2] == "col" else "bloom") and out[-1][0] + out[-1][1] == p[0]:
            o = out[-1]
            out[-1] = (o[0], o[1] + p[1], o[2], o[3], -1)
        elif p[2] == "col":
            out.append((p[0], p[1], "rg", p[3], -1))
        else:
            out.append(p)
    return out


TAIL_GUESS = 16384   # DuckDB reads the last 16 KiB of every file speculatively to find the footer


def cut_tail(size, pieces):
    """'colt' variant: split whichever non-footer piece straddles size-16384, so the
    speculative tail read never drags in a whole preceding column chunk."""
    t = size - TAIL_GUESS
    out = []
    for p in pieces:
        if p[2] != "footer" and p[0] < t < p[0] + p[1]:
            out.append((p[0], t - p[0], p[2], p[3], p[4]))
            out.append((t, p[0] + p[1] - t, p[2] + "_tail", p[3], p[4]))
        else:
            out.append(p)
    return out


def hash_pieces(path, pieces):
    segs = []
    with open(path, "rb") as fh:
        for off, ln, kind, rg, col in pieces:
            fh.seek(off)
            data = fh.read(ln)
            assert len(data) == ln
            segs.append([off, ln, hashlib.sha256(data).hexdigest(), kind, rg, col])
    return segs


def flat_bytes(files):
    # per file: u16 name len + name + u64 size + u32 nseg; per seg: u64 off + u32 len + 32B hash
    # (offsets are implied by lengths, so a tighter form is u32 len + 32B hash)
    full = sum(2 + len(n.encode()) + 12 + 44 * len(f["segments"]) for n, f in files.items())
    tight = sum(2 + len(n.encode()) + 12 + 36 * len(f["segments"]) for n, f in files.items())
    return full, tight


def main():
    head, prefix = sys.argv[1], sys.argv[2]
    con = duckdb.connect()
    con.execute("SET threads=1")
    names = sorted(n for n in os.listdir(head) if n.endswith(".parquet"))
    t0 = time.perf_counter()
    lay = {}
    obs_all = {}
    for n in names:
        size, pieces, obs = layout(con, os.path.join(head, n))
        lay[n] = (size, pieces)
        obs_all[n] = obs
    t_layout = time.perf_counter() - t0
    result = {"head": os.path.abspath(head), "n_files": len(names),
              "total_bytes": sum(s for s, _ in lay.values()), "layout_s": round(t_layout, 3)}
    for gran in ("col", "rg", "colt"):
        t0 = time.perf_counter()
        files = {}
        for n in names:
            size, pieces = lay[n]
            if gran == "rg":
                pieces = to_rg(pieces)
            if gran == "colt":
                pieces = cut_tail(size, pieces)
            segs = hash_pieces(os.path.join(head, n), pieces)
            files[n] = {"size": size, "merkle_root": merkle_root(size, segs), "segments": segs}
        t_hash = time.perf_counter() - t0
        doc = {"granularity": gran, "files": files}
        with open(f"{prefix}.{gran}.json", "w") as fh:
            json.dump(doc, fh)
        # the form a manifest would plausibly carry: [len, hex] per segment (offsets implied)
        compact = {n: {"bytes": f["size"], "seg": [[s[1], s[2]] for s in f["segments"]]}
                   for n, f in files.items()}
        cj = json.dumps(compact, separators=(",", ":"))
        roots = json.dumps({n: f["merkle_root"] for n, f in files.items()}, separators=(",", ":"))
        nseg = sum(len(f["segments"]) for f in files.values())
        full, tight = flat_bytes(files)
        kinds = {}
        for f in files.values():
            for s in f["segments"]:
                kinds[s[3]] = kinds.get(s[3], 0) + 1
        import zlib
        result[gran] = {
            "segments": nseg, "by_kind": kinds,
            "flat_bytes_off_len_hash": full, "flat_bytes_len_hash": tight,
            "json_bytes_len_hexhash": len(cj),
            "json_gzip_bytes": len(zlib.compress(cj.encode(), 6)),
            "json_roots_only_bytes": len(roots),
            "hash_s": round(t_hash, 3),
            "max_seg_bytes": max(s[1] for f in files.values() for s in f["segments"]),
        }
    # layout observations, aggregated
    agg = {"files_zero_row_groups": [n for n, o in obs_all.items() if o["n_rg"] == 0],
           "codecs": sorted({c for o in obs_all.values() for c in o["codecs"]}),
           "encodings": sorted({c for o in obs_all.values() for c in o["encodings"]}),
           "all_rg_chunks_contiguous": all(o["rg_chunks_contiguous"] for o in obs_all.values()),
           "gap_segments": sum(o["n_gap"] for o in obs_all.values()),
           "gap_bytes": sum(o["gap_bytes"] for o in obs_all.values()),
           "bloom_segments": sum(o["n_bloom"] for o in obs_all.values()),
           "bloom_bytes": sum(o["bloom_bytes"] for o in obs_all.values()),
           "bloom_without_length": sum(o["bloom_without_length"] for o in obs_all.values()),
           "footer_bytes": sum(o["footer_bytes"] for o in obs_all.values()),
           "max_footer_bytes": max(o["footer_bytes"] for o in obs_all.values()),
           "row_groups": sum(o["n_rg"] for o in obs_all.values()),
           "column_chunks": sum(o["n_col"] for o in obs_all.values()),
           "index_page_offset_present": any(o.get("index_page_offset_present") for o in obs_all.values()),
           "file_offset_differs": sum(o.get("file_offset_differs_from_chunk_start", 0) for o in obs_all.values())}
    result["layout"] = agg
    result["per_file"] = obs_all
    with open(f"{prefix}.stats.json", "w") as fh:
        json.dump(result, fh, indent=1)
    print(json.dumps({k: v for k, v in result.items() if k != "per_file"}, indent=1))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Write a source-sorted copy of a head's edge files, outside the head (spike only).
  python -I make_srcsort.py CORPUS_DIR ROW_GROUP_SIZE   ->  CORPUS_DIR/sedges-<rgs>/edges_src_<graph>.parquet
Same columns as edges_*.parquet, ORDER BY src_node, src_resource, target_resource."""
import duckdb, glob, os, sys, time
d, rgs = sys.argv[1], int(sys.argv[2])
out = os.path.join(d, f"sedges-{rgs}"); os.makedirs(out, exist_ok=True)
c = duckdb.connect(); t0 = time.time(); tot = 0
for f in sorted(glob.glob(os.path.join(d, "head", "edges_*.parquet"))):
    o = os.path.join(out, os.path.basename(f).replace("edges_", "edges_src_"))
    c.execute(f"COPY (SELECT * FROM read_parquet('{f}') ORDER BY src_node, src_resource, target_resource, src_tile, src_nodegroup) TO '{o}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs})")
    tot += os.path.getsize(o)
orig = sum(os.path.getsize(f) for f in glob.glob(os.path.join(d, "head", "edges_*.parquet")))
print(f"{out}: {tot/1048576:.1f} MiB (target-sorted originals {orig/1048576:.1f} MiB), {time.time()-t0:.1f}s")

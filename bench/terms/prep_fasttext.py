#!/usr/bin/env python3
"""Convert fastText wiki-news-300d-1M.vec.zip to a float32 .npy + word list.

Words in the file are sorted by corpus frequency; rank is kept (line order).
Run with `python -I` (downloaded data).
"""
import io, sys, zipfile
import numpy as np

zp, out = sys.argv[1], sys.argv[2]
z = zipfile.ZipFile(zp)
with z.open(z.namelist()[0]) as f:
    t = io.TextIOWrapper(f, encoding="utf-8", newline="\n")
    n, d = map(int, t.readline().split())
    M = np.lib.format.open_memmap(out + ".npy", mode="w+", dtype=np.float32, shape=(n, d))
    words = []
    for i, line in enumerate(t):
        w, rest = line.rstrip("\n").split(" ", 1)
        M[i] = np.array(rest.split(), dtype=np.float32)
        words.append(w)
    M.flush()
with open(out + ".words", "w", encoding="utf-8") as f:
    f.write("\n".join(words))
print(n, d, len(words), file=sys.stderr)

#!/usr/bin/env python3
"""Cost side of the spike: file sizes, int8 loss, scan latency, DuckDB check, OOV.

Writes results/cost.json. Large scratch Parquet goes to $SPIKE_DATA/out/cost/.
"""
import json, os, sys, time
import numpy as np
import pyarrow as pa, pyarrow.parquet as pq
import duckdb
import termlib as T
import run as R

OUT = os.path.join(T.SPIKE, "out", "cost")
os.makedirs(OUT, exist_ok=True)

def q8(M):
    return np.clip(np.rint(M * 127.0), -127, 127).astype(np.int8)

def write_vecs(path, ids, M):
    typ = pa.float32() if M.dtype == np.float32 else pa.int8()
    arr = pa.FixedSizeListArray.from_arrays(pa.array(M.reshape(-1), type=typ), M.shape[1])
    pq.write_table(pa.table({"sid": pa.array(ids, pa.int32()), "vec": arr}), path, compression="zstd")
    return os.path.getsize(path)

def med_ms(fn, n=30):
    ts = []
    for _ in range(n):
        t = time.perf_counter(); fn(); ts.append((time.perf_counter() - t) * 1e3)
    return float(np.median(ts))

def main():
    res = {}
    voc = T.Vocab(T.load_concepts())
    queries = T.resolve_concept_targets(voc, T.load_queries(os.path.join(T.HERE, "queries", "concepts.psv")))
    n = voc.n
    sups = {"static": T.Static(), "bge": T.Sentence()}

    # ---- 1. storage: one vector per distinct string
    labels = sorted({r["label"] for r in voc.rows})
    alts = sorted({a for r in voc.rows for a in r["alt"]} - set(labels))
    notes = [r["note"] for r in voc.rows if r["note"]]
    res["counts"] = dict(concepts=n, distinct_labels=len(labels), distinct_alt_labels=len(alts), notes=len(notes))
    st = {}
    for name, sup in sups.items():
        for part, strings in (("labels", labels), ("alts", alts), ("notes", notes)):
            M = sup.embed(strings)
            f32 = write_vecs(os.path.join(OUT, "%s-%s-f32.parquet" % (name, part)), range(len(strings)), M)
            i8 = write_vecs(os.path.join(OUT, "%s-%s-i8.parquet" % (name, part)), range(len(strings)), q8(M))
            st["%s/%s" % (name, part)] = dict(vectors=len(strings), dim=int(M.shape[1]), f32_parquet_bytes=f32,
                                              i8_parquet_bytes=i8, f32_raw_bytes=int(M.nbytes), i8_raw_bytes=int(M.size),
                                              f32_per_1000_concepts=round(f32 * 1000 / n), i8_per_1000_concepts=round(i8 * 1000 / n))
    res["storage"] = st

    # ---- 2. int8 loss: does the nearest label change?
    for name, sup in sups.items():
        ix = R.Index(voc, sup)
        U, U8 = ix.U, q8(ix.U).astype(np.float32)
        U8 /= np.maximum(1e-9, np.linalg.norm(U8, axis=1, keepdims=True))
        texts = sorted({R.parse(q)[2] for q in queries})
        Q = sup.embed(texts)
        Q8 = q8(Q).astype(np.float32); Q8 /= np.maximum(1e-9, np.linalg.norm(Q8, axis=1, keepdims=True))
        a, b = Q @ U.T, Q8 @ U8.T
        top5 = np.mean([len(set(np.argsort(-a[i])[:5]) & set(np.argsort(-b[i])[:5])) / 5 for i in range(len(texts))])
        res.setdefault("int8", {})[name] = dict(top1_agree=float((a.argmax(1) == b.argmax(1)).mean()),
                                                 top5_overlap=float(top5), max_abs_cos_err=float(np.abs(a - b).max()))
        # ---- 3. scan latency (numpy), single thread-agnostic
        q = Q[0]
        lat = dict(strings=int(U.shape[0]), dim=int(U.shape[1]), scan_ms=med_ms(lambda: U @ q))
        big = np.tile(U, (int(np.ceil(100000 / U.shape[0])), 1))[:100000]
        lat["scan_100k_ms"] = med_ms(lambda: big @ q, 10)
        ix.set_switches(alt=True)
        P = dict(mode="hyb", lam=0.3, gamma=0.8, alpha=0.5)
        ts = []
        for qq in queries:
            for c in (ix._sims, ix._q, ix._leafcache, ix.lex._cache, ix._ctx):
                c.clear()
            leaf, segs, flat, st_ = R.parse(qq)
            sup.embed([flat] + segs + [leaf])      # embedding cost is reported separately
            t = time.perf_counter(); R.m_compose(ix, qq, P); ts.append((time.perf_counter() - t) * 1e3)
        lat["hybrid_full_query_ms_median"] = float(np.median(ts)); lat["hybrid_full_query_ms_p95"] = float(np.percentile(ts, 95))
        res.setdefault("latency", {})[name] = lat
    # query embedding cost
    s = sups["bge"]; s.model()
    res["latency"]["bge"]["embed_one_query_ms"] = med_ms(lambda: s.model().encode(["gold metal"], normalize_embeddings=True), 30)
    res["latency"]["static"]["embed_one_query_ms"] = med_ms(lambda: sups["static"].raw("the precious yellow metal"), 30)
    hub = os.path.expanduser("~/.cache/huggingface/hub/models--BAAI--bge-small-en-v1.5/snapshots")
    for root, _, files in os.walk(hub):
        for f in files:
            if f == "pytorch_model.bin":
                res["bge_model_bytes_fp32"] = os.path.getsize(os.path.join(root, f))

    # ---- 4. DuckDB: the composition as SQL over Parquet
    sup = sups["bge"]
    ix = R.Index(voc, sup)
    for tag, M in (("f32", ix.U), ("i8", q8(ix.U))):
        write_vecs(os.path.join(OUT, "duck-vecs-%s.parquet" % tag), range(len(ix.strings)), M)
    pq.write_table(pa.table({"item": pa.array(range(n), pa.int32()), "label_sid": pa.array(ix.lab, pa.int32()),
                             "label": [r["label"] for r in voc.rows], "path": [voc.path(i) for i in range(n)]}),
                   os.path.join(OUT, "duck-items.parquet"))
    ai, ad, aa = [], [], []
    for i, a in enumerate(voc.anc):
        for d, j in enumerate(a):
            ai.append(i); ad.append(d + 1); aa.append(j)
    pq.write_table(pa.table({"item": pa.array(ai, pa.int32()), "depth": pa.array(ad, pa.int16()), "anc": pa.array(aa, pa.int32())}),
                   os.path.join(OUT, "duck-anc.parquet"))
    lam, gam = 0.3, 0.8
    ql, qc = sup.embed(["gold"])[0], sup.embed(["metal"])[0]
    dim = ix.U.shape[1]
    con = duckdb.connect()
    con.execute("SET threads=4")
    duck = {}
    for tag in ("f32", "i8"):
        sql = """
        WITH s AS (SELECT sid,
                          array_cosine_similarity(vec::FLOAT[{d}], $ql::FLOAT[{d}]) AS sl,
                          array_cosine_similarity(vec::FLOAT[{d}], $qc::FLOAT[{d}]) AS sc
                   FROM read_parquet('{o}/duck-vecs-{t}.parquet')),
             leaf AS (SELECT i.item, i.path, s.sl AS leaf FROM read_parquet('{o}/duck-items.parquet') i JOIN s ON s.sid = i.label_sid),
             ctx AS (SELECT a.item, max(pow({g}, a.depth - 1) * s.sc) AS ctx
                     FROM read_parquet('{o}/duck-anc.parquet') a
                     JOIN read_parquet('{o}/duck-items.parquet') i ON i.item = a.anc
                     JOIN s ON s.sid = i.label_sid GROUP BY a.item)
        SELECT leaf.item, leaf.path, leaf.leaf, coalesce(ctx.ctx, 0) AS ctx, leaf.leaf + {l} * coalesce(ctx.ctx, 0) AS score
        FROM leaf LEFT JOIN ctx USING (item) ORDER BY score DESC, item LIMIT 5
        """.format(d=dim, o=OUT, t=tag, g=gam, l=lam)
        args = {"ql": ql.tolist(), "qc": qc.tolist()}
        rows = con.execute(sql, args).fetchall()
        duck[tag] = dict(ms=med_ms(lambda: con.execute(sql, args).fetchall(), 15),
                         top=[(r[1], round(r[2], 4), round(r[3], 4), round(r[4], 4)) for r in rows])
    s_np, leaf, ctx = R.m_compose(ix, dict(q="gold", ctx="metal"), dict(mode="sem", lam=lam, gamma=gam))
    top = np.argsort(-s_np, kind="stable")[:5]
    duck["numpy_top"] = [(voc.path(int(i)), round(float(leaf[i]), 4), round(float(ctx[i]), 4), round(float(s_np[i]), 4)) for i in top]
    duck["f32_matches_numpy"] = [r[0] for r in duck["f32"]["top"]] == [r[0] for r in duck["numpy_top"]]
    duck["anc_rows"] = len(ai)
    duck["files_bytes"] = {f: os.path.getsize(os.path.join(OUT, f)) for f in os.listdir(OUT) if f.startswith("duck-")}
    duck["duckdb_version"] = duckdb.__version__
    res["duckdb"] = duck

    # ---- 5. static supplier: word table size and OOV by vocabulary cut
    st = sups["static"]
    def toks_of(strings):
        return {t for s in strings for t in st.tokens(s)}
    sets = dict(pref_labels=toks_of(labels), alt_labels=toks_of(alts),
                queries=toks_of([R.parse(q)[2] for q in queries]))
    def rank(w):
        return min((st.rank.get(c, 1 << 30) for c in (w, w.lower(), w.capitalize())))
    oov = {}
    for cut in (50000, 100000, 200000, 400000, 999994):
        oov[cut] = {k: dict(tokens=len(v), oov=sum(1 for w in v if rank(w) >= cut),
                            rate=round(sum(1 for w in v if rank(w) >= cut) / len(v), 4)) for k, v in sets.items()}
        # labels with NO in-vocabulary token (unembeddable)
        oov[cut]["labels_all_oov"] = sum(1 for s in labels if all(rank(w) >= cut for w in st.tokens(s)) )
    res["static_oov"] = oov
    res["static_oov_examples"] = sorted(w for w in sets["pref_labels"] if rank(w) >= 999994)[:40]
    words = open(os.path.join(T.SPIKE, "out", "ft1m.words"), encoding="utf-8").read().split("\n")
    tbl = {}
    for cut in (100000, 200000):
        order = np.argsort(np.array(words[:cut], dtype=object))
        M = np.asarray(st.M[:cut])
        M = M / np.maximum(1e-9, np.linalg.norm(M, axis=1, keepdims=True))
        for tag, X in (("i8", q8(M)), ("f32", M.astype(np.float32))):
            typ = pa.int8() if tag == "i8" else pa.float32()
            arr = pa.FixedSizeListArray.from_arrays(pa.array(X[order].reshape(-1), type=typ), X.shape[1])
            p = os.path.join(OUT, "words-%d-%s.parquet" % (cut, tag))
            pq.write_table(pa.table({"word": [words[i] for i in order], "vec": arr}), p, compression="zstd")
            tbl["%d/%s" % (cut, tag)] = os.path.getsize(p)
    tbl["1M/f32_npy"] = os.path.getsize(os.path.join(T.SPIKE, "out", "ft1m.npy"))
    tbl["1M/vec_zip_download"] = os.path.getsize(os.path.join(T.SPIKE, "dl-fasttext", "wiki-news-300d-1M.vec.zip"))
    res["static_word_table_bytes"] = tbl
    res["suppliers"] = {"static": dict(model=st.name, dim=st.dim), "bge": dict(model=sup.name, dim=int(dim))}
    json.dump(res, open(os.path.join(T.HERE, "results", "cost.json"), "w"), indent=1)
    print(json.dumps(res, indent=1)[:6000])

if __name__ == "__main__":
    main()

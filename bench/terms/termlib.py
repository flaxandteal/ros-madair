"""Shared pieces of the term-resolution spike: data loading, lexical scoring,
vector suppliers. Measurement code only — nothing here is engine code.
"""
import gzip, hashlib, json, os, re, unicodedata
import numpy as np
import scipy.sparse as sp

HERE = os.path.dirname(os.path.abspath(__file__))
SPIKE = os.environ.get("SPIKE_DATA", "/home/philtweir/Cód/Oscailte/magic/rm-bench-data/spike-terms")

STOP = set("""a an the of and or for to in on at by with from as is are was were be been it its that this
these those which who whom what when where how why used use using made make such into over under than then
there their his her our your my not no so very can could would should may might also only any some each
other between before after during about against through while one two something someone thing""".split())

# ------------------------------------------------------------------ text
_camel = re.compile(r"(?<=[a-z0-9])(?=[A-Z])")

def norm(s):
    s = _camel.sub(" ", s)
    s = unicodedata.normalize("NFKD", s)
    s = "".join(c for c in s if not unicodedata.combining(c)).lower()
    return re.sub(r"[^a-z0-9]+", " ", s).strip()

def stem(t):
    return t[:-1] if len(t) > 3 and t.endswith("s") and not t.endswith("ss") else t

def toks(s):
    return [stem(t) for t in norm(s).split()]

def content(tokens):
    return [t for t in tokens if t not in STOP]

def trigrams(s):
    s = " " + norm(s) + " "
    return {s[i:i + 3] for i in range(len(s) - 2)}

# ------------------------------------------------------------------ data
GRAFT_NOTE = "SYNTHETIC row grafted for the spike; not part of the AAT."

def load_concepts(path=None):
    """AAT Materials + Colors (real) plus the small synthetic Gold graft."""
    path = path or os.path.join(HERE, "data", "aat_materials_colors.jsonl.gz")
    rows = [json.loads(l) for l in gzip.open(path, "rt", encoding="utf-8")]
    plastic = next(r["id"] for r in rows if r["label"] == "plastic" and r["qualifier"] == "material")
    def g(i, label, parent):
        return dict(id="syn:" + i, label=label, qualifier="", alt=[], note="", parent=parent,
                    kind="Synthetic", root="Materials", synthetic=True)
    rows += [g("plastic-by-colour", "by colour", plastic),
             g("plastic-gold", "gold", "syn:plastic-by-colour"),
             g("plastic-silver", "silver", "syn:plastic-by-colour"),
             g("plastic-ivory", "ivory", "syn:plastic-by-colour")]
    for r in rows:
        r.setdefault("synthetic", False)
        r["ctx_extra"] = []
    return rows

def load_schema(path=None):
    path = path or os.path.join(HERE, "data", "schema.jsonl")
    rows = []
    for l in open(path, encoding="utf-8"):
        r = json.loads(l)
        alias = r["alias"].replace("_", " ").strip()
        r["label"] = r["name"].strip()
        r["alt"] = [alias] if alias and norm(alias) != norm(r["label"]) else []
        r["note"] = r["desc"] or ""
        r["qualifier"] = ""
        r["ctx_extra"] = [x for x in (r["cls"], r["prop"]) if x]   # ontology labels
        rows.append(r)
    return rows

class Vocab:
    """Items with parent links; ancestors nearest-first."""
    def __init__(self, rows):
        self.rows = rows
        self.ids = [r["id"] for r in rows]
        self.ix = {r["id"]: i for i, r in enumerate(rows)}
        self.n = len(rows)
        self.anc = []
        for r in rows:
            a, p = [], r["parent"]
            while p is not None and p in self.ix:
                a.append(self.ix[p]); p = rows[self.ix[p]]["parent"]
            self.anc.append(a)
        self.depth_max = max(len(a) for a in self.anc)

    def path(self, i, sep=" > "):
        return sep.join([self.rows[j]["label"] for j in reversed(self.anc[i])] + [self.rows[i]["label"]])

def load_queries(path):
    out = []
    for l in open(path, encoding="utf-8"):
        l = l.strip()
        if not l or l.startswith("#"):
            continue
        cls, q, ctx, tgt = [x.strip() for x in l.split("|")]
        out.append(dict(cls=cls, q=q, ctx=ctx or None, targets=[t.strip() for t in tgt.split(";") if t.strip()]))
    return out

def resolve_concept_targets(voc, queries):
    by = {}
    for i, r in enumerate(voc.rows):
        by.setdefault(r["label"].lower(), []).append(i)
    for q in queries:
        ids = []
        for t in q["targets"]:
            if t.startswith("syn:"):
                ids.append(voc.ix[t]); continue
            m = re.match(r"^(.*?)\s*(?:\((.*)\)|@\s*(.*))?$", t)
            lab, qual, word = m.group(1).lower(), m.group(2), m.group(3)
            c = [i for i in by.get(lab, []) if not voc.rows[i]["synthetic"]]
            if qual is not None:
                c = [i for i in c if voc.rows[i]["qualifier"] == qual]
            if word is not None:
                c = [i for i in c if any(word in voc.rows[j]["label"].lower() for j in voc.anc[i])]
            if len(c) != 1:
                raise SystemExit("target %r of %r resolves to %d rows: %s" % (
                    t, q["q"], len(c), [(voc.rows[i]["qualifier"], voc.path(i)) for i in by.get(lab, [])]))
            ids.append(c[0])
        q["tix"] = ids
    return queries

def resolve_schema_targets(voc, queries):
    paths = {}
    for i, r in enumerate(voc.rows):
        paths[r["source"] + ":" + norm(voc.path(i))] = i
    for q in queries:
        ids = []
        for t in q["targets"]:
            if t.startswith("name="):
                c = [i for i, r in enumerate(voc.rows) if norm(r["label"]) == norm(t[5:])]
                if not c:
                    raise SystemExit("no node named %r" % t)
                ids += c
            else:
                src, p = t.split(":", 1)
                k = src + ":" + norm(p)
                if k not in paths:
                    raise SystemExit("schema target not found: %r (query %r)" % (t, q["q"]))
                ids.append(paths[k])
        q["tix"] = ids
    return queries

def split_of(q):
    """Deterministic dev/test half by hash of the query text."""
    h = hashlib.md5((q["cls"] + "|" + q["q"] + "|" + (q["ctx"] or "")).encode()).digest()[0]
    return "dev" if h % 2 == 0 else "test"

# ------------------------------------------------------------------ lexical
def osa(a, b):
    """Optimal-string-alignment distance (Levenshtein + adjacent transposition)."""
    if a == b:
        return 0
    p2, p1 = None, list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        for j in range(1, len(b) + 1):
            c = 0 if a[i - 1] == b[j - 1] else 1
            cur[j] = min(p1[j] + 1, cur[j - 1] + 1, p1[j - 1] + c)
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                cur[j] = min(cur[j], p2[j - 2] + 1)
        p2, p1 = p1, cur
    return p1[len(b)]

class Lex:
    """Lexical similarity of a query against a fixed list of strings.

    score = 1.0 on normalised equality, else
            0.9 * max(token-F1, trigram-Dice, 1 - edit distance / length).
    Edit distance (OSA) is only computed for strings the trigram test finds close.
    """
    def __init__(self, strings):
        self.strings = strings
        self.norms = np.array([" ".join(toks(s)) for s in strings], dtype=object)
        self.tokl = [set(toks(s)) for s in strings]
        self.surf = [norm(s) for s in strings]
        self.tv, self.gv = {}, {}
        tr, tc, gr, gc = [], [], [], []
        for i, s in enumerate(strings):
            for t in self.tokl[i]:
                tr.append(i); tc.append(self.tv.setdefault(t, len(self.tv)))
            for g in trigrams(s):
                gr.append(i); gc.append(self.gv.setdefault(g, len(self.gv)))
        n = len(strings)
        self.T = sp.csr_matrix((np.ones(len(tr), np.float32), (tr, tc)), shape=(n, max(1, len(self.tv))))
        self.G = sp.csr_matrix((np.ones(len(gr), np.float32), (gr, gc)), shape=(n, max(1, len(self.gv))))
        self.nt = np.maximum(1, np.asarray(self.T.sum(1)).ravel())
        self.ng = np.maximum(1, np.asarray(self.G.sum(1)).ravel())
        self._cache = {}

    def contain(self, q):
        """Share of the query's content tokens found in each string (context evidence)."""
        k = ("c", q)
        if k not in self._cache:
            qt = set(content(toks(q))) or set(toks(q))
            tv = np.zeros(self.T.shape[1], np.float32)
            for t in qt:
                if t in self.tv: tv[self.tv[t]] = 1
            self._cache[k] = (self.T @ tv) / max(1, len(qt))
        return self._cache[k]

    def score(self, q):
        if q in self._cache:
            return self._cache[q]
        qt = set(toks(q)); qg = trigrams(q)
        tv = np.zeros(self.T.shape[1], np.float32)
        for t in qt:
            if t in self.tv: tv[self.tv[t]] = 1
        gvv = np.zeros(self.G.shape[1], np.float32)
        for g in qg:
            if g in self.gv: gvv[self.gv[g]] = 1
        o = self.T @ tv
        f1 = 2 * o / (len(qt) + self.nt) if qt else np.zeros(len(self.strings), np.float32)
        dice = 2 * (self.G @ gvv) / (len(qg) + self.ng)
        s = np.maximum(f1, dice)
        qn = norm(q)
        for j in np.nonzero(dice >= 0.3)[0]:
            b = self.surf[j]
            if abs(len(b) - len(qn)) <= 3:
                s[j] = max(s[j], 1.0 - osa(qn, b) / max(len(qn), len(b)))
        s = 0.9 * s
        s[self.norms == " ".join(toks(q))] = 1.0
        self._cache[q] = s.astype(np.float32)
        return self._cache[q]

class BM25:
    """Okapi BM25 over a list of documents (the lexical control for scope notes)."""
    def __init__(self, docs, k1=1.2, b=0.75):
        tl = [content(toks(d)) for d in docs]
        self.v = {}
        rows, cols, vals = [], [], []
        import collections
        df = collections.Counter(t for d in tl for t in set(d))
        avg = max(1.0, np.mean([len(d) for d in tl]))
        n = len(docs)
        for i, d in enumerate(tl):
            for t, tf in collections.Counter(d).items():
                idf = np.log(1 + (n - df[t] + 0.5) / (df[t] + 0.5))
                rows.append(i); cols.append(self.v.setdefault(t, len(self.v)))
                vals.append(idf * tf * (k1 + 1) / (tf + k1 * (1 - b + b * len(d) / avg)))
        self.W = sp.csr_matrix((np.array(vals, np.float32), (rows, cols)), shape=(n, max(1, len(self.v))))

    def score(self, q):
        qv = np.zeros(self.W.shape[1], np.float32)
        for t in set(content(toks(q))):
            if t in self.v: qv[self.v[t]] = 1
        return self.W @ qv

# ------------------------------------------------------------------ suppliers
class Static:
    """A: static word vectors (fastText wiki-news-300d-1M), lookup + average."""
    name = "fasttext-wiki-news-300d-1M"
    instr = ""
    def __init__(self, max_words=None):
        self.M = np.load(os.path.join(SPIKE, "out", "ft1m.npy"), mmap_mode="r")
        words = open(os.path.join(SPIKE, "out", "ft1m.words"), encoding="utf-8").read().split("\n")
        if max_words:
            words = words[:max_words]
        self.rank = {}
        for i, w in enumerate(words):
            self.rank.setdefault(w, i)
        self.dim = self.M.shape[1]
        self.max_words = max_words or len(words)
        self._c = {}
        self.seen, self.oov = {}, {}

    def tokens(self, s):
        out = []
        for t in re.findall(r"[A-Za-z][A-Za-z']*|\d+", _camel.sub(" ", s)):
            if t.lower() not in STOP:
                out.append(t)
        return out

    def word(self, w, kind=None):
        for c in (w, w.lower(), w.capitalize()):
            i = self.rank.get(c)
            if i is not None:
                if kind: self.seen.setdefault(kind, set()).add(w.lower())
                return np.asarray(self.M[i])
        if kind:
            self.seen.setdefault(kind, set()).add(w.lower())
            self.oov.setdefault(kind, set()).add(w.lower())
        return None

    def raw(self, s, kind=None, weights=None):
        """Unnormalised (weighted) mean of word vectors; zero if all OOV."""
        vs, ws = [], []
        for t in self.tokens(s):
            v = self.word(t, kind)
            if v is not None:
                vs.append(v); ws.append(1.0 if weights is None else weights(t))
        if not vs:
            return np.zeros(self.dim, np.float32)
        return (np.asarray(vs) * np.asarray(ws, np.float32)[:, None]).sum(0) / max(1e-9, sum(ws))

    def embed(self, strings, kind=None):
        out = np.zeros((len(strings), self.dim), np.float32)
        for i, s in enumerate(strings):
            k = s
            if k not in self._c:
                v = self.raw(s, kind)
                n = np.linalg.norm(v)
                self._c[k] = v / n if n > 0 else v
            elif kind:
                self.raw(s, kind)
            out[i] = self._c[k]
        return out

class Sentence:
    """B: small sentence-embedding model, cached on disk under SPIKE/out/cache."""
    def __init__(self, model="BAAI/bge-small-en-v1.5"):
        self.name = model
        # bge v1.5 retrieval instruction: used ONLY for query -> scope-note (passage) matching
        self.instr = "Represent this sentence for searching relevant passages: " if "bge" in model else ""
        self._m = None
        self._c = {}
        self.cache = os.path.join(SPIKE, "out", "cache-" + model.replace("/", "--") + ".npz")
        if os.path.exists(self.cache):
            z = np.load(self.cache, allow_pickle=True)
            self._c = dict(zip(z["k"].tolist(), z["v"]))
        self.dim = None
        self.dirty = False

    def model(self):
        if self._m is None:
            from sentence_transformers import SentenceTransformer
            self._m = SentenceTransformer(self.name, device="cpu")
        return self._m

    def embed(self, strings, kind=None):
        miss = sorted({s for s in strings if s not in self._c})
        if miss:
            v = self.model().encode(miss, batch_size=128, normalize_embeddings=True,
                                    show_progress_bar=len(miss) > 2000).astype(np.float32)
            self._c.update(zip(miss, v)); self.dirty = True
        out = np.stack([self._c[s] for s in strings]) if strings else np.zeros((0, 384), np.float32)
        self.dim = out.shape[1]
        return out

    def save(self):
        if self.dirty:
            k = np.array(list(self._c.keys()), dtype=object)
            np.savez(self.cache, k=k, v=np.stack([self._c[x] for x in k]))
            self.dirty = False

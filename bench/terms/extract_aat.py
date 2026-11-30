#!/usr/bin/env python3
"""Extract a hierarchical sub-vocabulary from the Getty AAT N-Triples dump.

Input : explicit.zip from http://aatdownloads.getty.edu/VocabData/explicit.zip
        (Getty AAT, Open Data Commons Attribution License 1.0).
Output: concepts.jsonl — one row per concept under the chosen roots:
        id, label (bare term, qualifier stripped), qualifier, alt (English
        alt labels), note (English scope note), parent (broaderPreferred),
        kind (Concept / GuideTerm / Hierarchy / Facet), root.

Run with `python -I` — the dump is untrusted downloaded data.
"""
import json, re, sys, zipfile, io, collections

AAT = "http://vocab.getty.edu/aat/"
GVP = "http://vocab.getty.edu/ontology#"
ROOTS = {"300010357": "Materials", "300131647": "Colors"}

def lines(z, name):
    with z.open(name) as f:
        for raw in io.TextIOWrapper(f, encoding="utf-8"):
            yield raw

TRIPLE = re.compile(r'^<([^>]*)> <([^>]*)> (.*) \.\s*$')
LIT = re.compile(r'^"((?:[^"\\]|\\.)*)"(?:@([A-Za-z-]+))?')

def unesc(s):
    return json.loads('"' + s + '"') if "\\" in s else s

def main(zip_path, out_path, max_n=None):
    z = zipfile.ZipFile(zip_path)
    parent = {}
    for l in lines(z, "AATOut_HierarchicalRels.nt"):
        if "broaderPreferred>" not in l:
            continue
        m = TRIPLE.match(l)
        s, o = m.group(1), m.group(3).strip("<>")
        if s.startswith(AAT) and o.startswith(AAT):
            parent[s[len(AAT):]] = o[len(AAT):]
    children = collections.defaultdict(list)
    for c, p in parent.items():
        children[p].append(c)
    keep, root_of = set(), {}
    for r in ROOTS:
        stack = [r]
        while stack:
            c = stack.pop()
            if c in keep:
                continue
            keep.add(c); root_of[c] = r
            stack.extend(children.get(c, ()))
    kind = {}
    for l in lines(z, "AATOut_1Subjects.nt"):
        if "22-rdf-syntax-ns#type>" not in l:
            continue
        m = TRIPLE.match(l)
        s = m.group(1)[len(AAT):]
        if s in keep:
            t = m.group(3).strip("<>")
            if t.startswith(GVP):
                kind[s] = t[len(GVP):]
    # terms
    pref, alts = {}, collections.defaultdict(list)
    term = {}  # term uri -> dict
    for l in lines(z, "AATOut_2Terms.nt"):
        m = TRIPLE.match(l)
        if not m:
            continue
        s, p, o = m.groups()
        if s.startswith(AAT + "term/"):
            if p in (GVP + "term", GVP + "qualifier"):
                lm = LIT.match(o)
                if lm and (lm.group(2) or "").lower().startswith("en"):
                    term.setdefault(s, {})[p[len(GVP):]] = unesc(lm.group(1))
        elif s.startswith(AAT):
            sid = s[len(AAT):]
            if sid not in keep:
                continue
            if p.endswith("ontology#prefLabelGVP"):
                pref[sid] = o.strip("<>")
            elif p.endswith("skos-xl#altLabel") or p.endswith("skos-xl#prefLabel"):
                alts[sid].append(o.strip("<>"))
    note_of, note_text = collections.defaultdict(list), {}
    for l in lines(z, "AATOut_ScopeNotes.nt"):
        m = TRIPLE.match(l)
        if not m:
            continue
        s, p, o = m.groups()
        if p.endswith("core#scopeNote") and s[len(AAT):] in keep:
            note_of[s[len(AAT):]].append(o.strip("<>"))
        elif p.endswith("22-rdf-syntax-ns#value"):
            lm = LIT.match(o)
            if lm and (lm.group(2) or "").lower() == "en":
                note_text[s] = unesc(lm.group(1))
    n = 0
    with open(out_path, "w") as out:
        for c in sorted(keep):
            pt = term.get(pref.get(c, ""), {})
            label = pt.get("term")
            if not label:
                # GVP preferred term not English: take first English term
                for a in alts[c]:
                    if term.get(a, {}).get("term"):
                        pt = term[a]; label = pt["term"]; break
            if not label:
                continue
            al = []
            for a in alts[c]:
                t = term.get(a, {}).get("term")
                if t and t != label and t not in al:
                    al.append(t)
            note = next((note_text[x] for x in note_of[c] if x in note_text), "")
            out.write(json.dumps({
                "id": c, "label": label, "qualifier": pt.get("qualifier", ""),
                "alt": al, "note": note,
                "parent": parent.get(c) if c not in ROOTS else None,
                "kind": kind.get(c, ""), "root": ROOTS[root_of[c]],
            }, ensure_ascii=False) + "\n")
            n += 1
    print("wrote", n, "of", len(keep), file=sys.stderr)

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])

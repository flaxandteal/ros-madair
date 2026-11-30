#!/usr/bin/env python3
"""Flatten model graphs into schema elements (graphs and nodes) for the spike.

Sources (read-only):
  * Arches graph JSON  (nodes + edges)        e.g. alizarin tests/data/models
  * alizarin CSV models (graph.csv + nodes.csv) e.g. example/aonach_mor/graphs

Output: schema.jsonl — id, kind (graph|node), graph, name, alias, datatype,
cls / prop (ontology class and parent-property local names, humanised),
parent (id of the parent node, or of the graph), desc, source.
The "path" of a node is graph > ancestor nodes > node, via `parent`.
"""
import csv, json, os, re, sys

def local(uri):
    if not uri:
        return ""
    uri = uri.split("|")[0]
    return re.split(r"[/#]", uri)[-1].replace("_", " ").strip()

def s(v):
    if isinstance(v, dict):
        return v.get("en") or next(iter(v.values()), "") or ""
    return v or ""

def from_json(path, src, out):
    g = json.load(open(path))
    g = g["graph"][0] if "graph" in g else g
    gname = s(g["name"]); gid = "g:%s/%s" % (src, gname)
    nodes = {n["nodeid"]: n for n in g["nodes"]}
    par = {e["rangenode_id"]: e["domainnode_id"] for e in g["edges"]}
    root = next(n for n in g["nodes"] if n.get("istopnode"))
    out.append(dict(id=gid, kind="graph", graph=gname, name=gname, alias=g.get("slug") or "",
                    datatype="", cls=local(root.get("ontologyclass")), prop="", parent=None,
                    desc=s(g.get("description")), source=src))
    for nid, n in nodes.items():
        if n.get("istopnode"):
            continue
        p = par.get(nid)
        pid = gid if (p is None or nodes[p].get("istopnode")) else "n:%s/%s:%s" % (src, gname, p)
        d = s(n.get("description"))
        if d == "Represents a single node in a graph":
            d = ""
        out.append(dict(id="n:%s/%s:%s" % (src, gname, nid), kind="node", graph=gname, name=s(n["name"]),
                        alias=n.get("alias") or "", datatype=n["datatype"],
                        cls=local(n.get("ontologyclass")), prop=local(n.get("parentproperty")),
                        parent=pid, desc=d, source=src))

def from_csv(d, src, out):
    g = next(csv.DictReader(open(os.path.join(d, "graph.csv"))))
    gname = g["name"]; gid = "g:%s/%s" % (src, gname)
    out.append(dict(id=gid, kind="graph", graph=gname, name=gname, alias=os.path.basename(d),
                    datatype="", cls=local(g.get("ontology_class")), prop="", parent=None,
                    desc=g.get("description", ""), source=src))
    for n in csv.DictReader(open(os.path.join(d, "nodes.csv"))):
        pid = "n:%s/%s:%s" % (src, gname, n["parent_alias"]) if n["parent_alias"] else gid
        out.append(dict(id="n:%s/%s:%s" % (src, gname, n["alias"]), kind="node", graph=gname, name=n["name"],
                        alias=n["alias"], datatype=n["datatype"], cls=local(n["ontology_class"]),
                        prop=local(n["parent_property"]), parent=pid, desc=n.get("description", ""),
                        source=src))

if __name__ == "__main__":
    out = []
    outp = sys.argv[1]
    for a in sys.argv[2:]:
        src, path = a.split("=", 1)
        if path.endswith(".json"):
            from_json(path, src, out)
        else:
            for d in sorted(os.listdir(path)):
                if os.path.exists(os.path.join(path, d, "nodes.csv")):
                    from_csv(os.path.join(path, d), src, out)
    with open(outp, "w") as f:
        for r in out:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    print(len(out), "schema elements", file=sys.stderr)

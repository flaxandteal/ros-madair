#!/usr/bin/env python3
"""Parse the official CIDOC-CRM and CRMinf RDFS into one compact JSON.

Usage: python3 -I build_ontology.py <CIDOC_CRM.rdf> <CRMinf.rdf> > ontology.json

Only the standard library is used. Identifiers are the local names of the
official RDFS (E21_Person, P14_carried_out_by, I2_Belief, J4_that, ...).
Classes of other extensions that CRMinf refers to (CRMsci S4, ...) are kept
with the local name, flagged "external".
"""
import hashlib, json, re, sys
import xml.etree.ElementTree as ET

RDF = "{http://www.w3.org/1999/02/22-rdf-syntax-ns#}"
RDFS = "{http://www.w3.org/2000/01/rdf-schema#}"
OWL = "{http://www.w3.org/2002/07/owl#}"
XML = "{http://www.w3.org/XML/1998/namespace}"
LITERAL = "http://www.w3.org/2000/01/rdf-schema#Literal"


def local(uri):
    if uri == LITERAL:
        return "rdfs:Literal"
    return uri.rstrip("/").rsplit("/", 1)[-1].rsplit("#", 1)[-1]


def parse(path, source, classes, props, meta):
    raw = open(path, "rb").read()
    root = ET.fromstring(raw)
    info = root.find(f"{OWL}Ontology/{OWL}versionInfo")
    meta.append({
        "source": source,
        "file": path.rsplit("/", 1)[-1],
        "sha256": hashlib.sha256(raw).hexdigest(),
        "versionInfo": info.text if info is not None else None,
    })
    for el in root:
        about = el.get(f"{RDF}about")
        if about is None:
            continue
        ident = local(about)
        external = about.startswith("http") and source not in about.lower()
        label = None
        for l in el.findall(f"{RDFS}label"):
            if l.get(f"{XML}lang") in ("en", None) and label is None:
                label = l.text
        if el.tag == f"{RDFS}Class":
            c = classes.setdefault(ident, {"label": label, "parents": [], "source": source})
            if external:
                c["external"] = True
            if label and not c.get("label"):
                c["label"] = label
            for s in el.findall(f"{RDFS}subClassOf"):
                p = local(s.get(f"{RDF}resource"))
                if p not in c["parents"]:
                    c["parents"].append(p)
        elif el.tag == f"{RDF}Property":
            p = props.setdefault(ident, {"label": label, "parents": [], "domain": None,
                                         "range": None, "inverse": None, "source": source})
            for s in el.findall(f"{RDFS}subPropertyOf"):
                q = local(s.get(f"{RDF}resource"))
                if q not in p["parents"]:
                    p["parents"].append(q)
            d = el.find(f"{RDFS}domain")
            r = el.find(f"{RDFS}range")
            inv = el.find(f"{OWL}inverseOf")
            if d is not None:
                p["domain"] = local(d.get(f"{RDF}resource"))
            if r is not None:
                p["range"] = local(r.get(f"{RDF}resource"))
            if inv is not None:
                p["inverse"] = local(inv.get(f"{RDF}resource"))


def main():
    crm, inf = sys.argv[1], sys.argv[2]
    classes, props, meta = {}, {}, []
    parse(crm, "cidoc-crm", classes, props, meta)
    parse(inf, "crminf", classes, props, meta)
    # make inverse links symmetric
    for k, p in list(props.items()):
        if p["inverse"] and p["inverse"] in props and not props[p["inverse"]]["inverse"]:
            props[p["inverse"]]["inverse"] = k
    # classes referred to but not declared (parents, domains, ranges)
    for c in list(classes.values()):
        for par in c["parents"]:
            classes.setdefault(par, {"label": None, "parents": [], "source": "undeclared", "external": True})
    for p in props.values():
        for x in (p["domain"], p["range"]):
            if x and x != "rdfs:Literal":
                classes.setdefault(x, {"label": None, "parents": [], "source": "undeclared", "external": True})
    for k, c in classes.items():
        if not c.get("label"):
            c["label"] = re.sub(r"^[A-Z]+\d+_", "", k).replace("_", " ")
    json.dump({"meta": meta, "classes": classes, "properties": props}, sys.stdout,
              indent=1, sort_keys=True, ensure_ascii=False)


if __name__ == "__main__":
    main()

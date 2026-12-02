#!/usr/bin/env python3
"""Flatten the Cairn model CSVs (read only) into one field list.

Usage: python3 build_cairn_fields.py "$CAIRN_MODEL_DIR" > cairn_fields.csv
CAIRN_MODEL_DIR is cairn-world/worlds/cairn/model.
"""
import csv, os, sys

d = sys.argv[1]
models = list(csv.DictReader(open(os.path.join(d, "models.csv"), newline="")))
w = csv.writer(sys.stdout, lineterminator="\n")
w.writerow(["model", "model_class", "field", "inside_field", "label", "datatype",
            "class", "property", "links_to"])
for m in models:
    for r in csv.DictReader(open(os.path.join(d, m["alias"] + ".csv"), newline="")):
        w.writerow([m["name"], m["ontology_class"], r["alias"], r.get("parent_alias") or "",
                    r["name"], r["datatype"], r["ontology_class"], r["parent_property"],
                    r.get("target_model") or r.get("collection_name") or ""])

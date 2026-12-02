#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Smoke test of the `ros_madair` Python module against an emitted head.

The crate is a `cdylib` built with pyo3's `extension-module`, so it has no Rust
tests (they could not link). This drives the built module instead:

    cargo build --release -j2 -p ros-madair-python
    mkdir -p /tmp/rm-py && cp target/release/libros_madair.so /tmp/rm-py/ros_madair.abi3.so
    python3 -I crates/ros-madair-python/tests/smoke.py /tmp/rm-py <head dir> <graph.json> \
        [--date ALIAS] [--text WORD] [--link ALIAS] [--emit target/release/ros-madair-emit]

(`maturin develop -m crates/ros-madair-python/Cargo.toml` installs the same
module into the active environment; then pass `-` as the module directory.)

<graph.json> is the model the head was emitted from. Exits 1 if a call that
must work fails. `--date` / `--text` / `--link` name a date-or-edtf field, a
word of the head's text index and a link field, to exercise those leaves of the
query IR; each is skipped when not given.

`--emit` names the `ros-madair-emit` binary and adds THE GATE: the script
writes a small corpus of its own, emits a full head, a tiered head and an
overlay from it, and checks that `Reader` (which opens through the gated
`open_layers`) refuses a format 7 head and a tampered one, refuses a field and
a model a tier excludes by name, holds no link into an excluded model, reads a
two-layer stack composed, reports `layer_trust()`, and applies a strict policy
with a pinned signer key. Without `--emit` those checks are skipped (said so).
"""
import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ap = argparse.ArgumentParser()
ap.add_argument("module_dir")
ap.add_argument("head")
ap.add_argument("graph")
ap.add_argument("--date")
ap.add_argument("--text")
ap.add_argument("--link")
ap.add_argument("--emit")
a = ap.parse_args()
if a.module_dir != "-":
    sys.path.insert(0, a.module_dir)
import ros_madair  # noqa: E402

failed = []


def must(name, fn, check=lambda v: True):
    try:
        v = fn()
    except Exception as e:  # noqa: BLE001
        failed.append(name)
        print("FAIL", name, "->", type(e).__name__, str(e)[:300])
        return None
    if not check(v):
        failed.append(name)
        print("FAIL", name, "-> unexpected", repr(v)[:200])
        return None
    print("ok  ", name, "->", len(v) if isinstance(v, (list, str)) else v)
    return v


def refuses(name, fn, *saying):
    """`fn` must raise ValueError; its message must contain every `saying`."""
    try:
        fn()
    except ValueError as e:
        missing = [w for w in saying if w not in str(e)]
        if missing:
            failed.append(name)
            print("FAIL", name, "-> refused, but without", missing, ":", str(e)[:300])
            return
        print("ok  ", name, "-> ValueError:", str(e)[:120])
        return
    failed.append(name)
    print("FAIL", name, "-> answered instead of raising ValueError")


graph = ros_madair.Graph(open(a.graph).read())
reader = ros_madair.Reader(a.head)
manifest = open(os.path.join(a.head, "manifest.json")).read()


def ir(where=None, measure="select_ids"):
    q = {"model": graph.graph_id, "measures": [measure]}
    if where is not None:
        q["where"] = where
    return json.dumps(q)


assert sorted(n for n in dir(ros_madair) if not n.startswith("_")) == ["Graph", "Reader"]
ids = must("resolve (no where)", lambda: reader.resolve(ir(), graph), lambda v: isinstance(v, list))
n = must("count (no where)", lambda: reader.count(ir(), graph), lambda v: isinstance(v, int))
must("count with the head's manifest (its handler set)", lambda: reader.count(ir(), graph, manifest),
     lambda v: v == n)
if ids:
    must("resource_tiles", lambda: reader.resource_tiles(ids[0]), lambda v: json.loads(v) is not None)
    must("hydrate", lambda: reader.hydrate(ids[0], graph), lambda v: isinstance(json.loads(v), dict))
if a.date:
    # Keys are day numbers (alizarin's quantize_date space). The module has no
    # quantiser of its own: a caller gets them from alizarin (`quantize_edtf`).
    lo, hi = -10_000_000, 10_000_000
    inside = must("range over all days", lambda: reader.count(ir({"range": {"path": a.date, "lo": lo, "hi": hi}}), graph))
    b = must("before day 0", lambda: reader.count(ir({"before": {"path": a.date, "key": 0}}), graph))
    f = must("after day 0", lambda: reader.count(ir({"after": {"path": a.date, "key": 0}}), graph))
    if None not in (inside, b, f) and (b > inside or f > inside):
        failed.append("before/after within the all-days range")
if a.text:
    must("text filter", lambda: reader.count(ir({"text": {"query": a.text}}), graph))
if a.link:
    must("has_link", lambda: reader.count(ir({"has_link": {"path": a.link}}), graph))
refuses("malformed IR", lambda: reader.count("{", graph))
refuses("unknown field", lambda: reader.count(ir({"has_link": {"path": "zq-no-such-field"}}), graph))
refuses("not a graph", lambda: ros_madair.Graph("[]"))


# ------------------------------------------------------------------ the gate
G_BUILDING = "a1000000-0000-4000-8000-000000000001"
G_PERSON = "a1000000-0000-4000-8000-000000000002"
NG_OPEN, N_KIND, N_OWNER = (f"a2000000-0000-4000-8000-0000000000a{i}" for i in range(3))
NG_SECRET, N_SECRET = (f"a2000000-0000-4000-8000-0000000000c{i}" for i in range(2))
NG_PNAME, N_PNAME = (f"a2000000-0000-4000-8000-0000000000e{i}" for i in range(2))
B1, B2, B3 = (f"a3000000-0000-4000-8000-00000000000{i}" for i in (1, 2, 3))
P1 = "a3000000-0000-4000-8000-000000000011"


def gate_graph(gid, name, groups):
    """`groups`: [(nodegroup id, alias, [(node id, alias, datatype)])]."""
    root = {"nodeid": gid[:-1] + "f", "name": name, "alias": name.lower(), "datatype": "semantic",
            "graph_id": gid, "istopnode": True}
    nodes, edges, nodegroups = [root], [], []

    def node(nid, ng, alias, datatype):
        nodes.append({"nodeid": nid, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": datatype,
                      "graph_id": gid, "istopnode": False, "is_collector": nid == ng, "isrequired": False,
                      "issearchable": True, "exportable": False, "sortorder": 0})

    def edge(a, b):
        edges.append({"edgeid": f"e{len(edges)}", "domainnode_id": a, "rangenode_id": b, "graph_id": gid})

    for ng, alias, fields in groups:
        node(ng, ng, alias, "semantic")
        edge(root["nodeid"], ng)
        nodegroups.append({"nodegroupid": ng, "cardinality": "1", "parentnodegroup_id": None})
        for nid, falias, datatype in fields:
            node(nid, ng, falias, datatype)
            edge(ng, nid)
    return {"graph": [{"graphid": gid, "name": name, "root": root, "nodes": nodes, "nodegroups": nodegroups,
                       "edges": edges}]}


def gate_text(v):
    return {"en": {"value": v, "direction": "ltr"}}


def gate_resource(gid, rid, name, tiles):
    return {
        "resourceinstance": {"resourceinstanceid": rid, "graph_id": gid, "name": name, "legacyid": None,
                             "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
        "tiles": [{"tileid": "a4%s%s" % (ng[-2:], rid[4:]), "nodegroup_id": ng, "parenttile_id": None,
                   "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": None, "data": data}
                  for ng, data in tiles],
    }


def gate_corpus(root, resources):
    (root / "graphs").mkdir(parents=True)
    (root / "resources" / "all").mkdir(parents=True)
    building = gate_graph(G_BUILDING, "Building", [
        (NG_OPEN, "open", [(N_KIND, "kind", "string"), (N_OWNER, "owner", "resource-instance")]),
        (NG_SECRET, "secretgroup", [(N_SECRET, "secret", "string")])])
    person = gate_graph(G_PERSON, "Person", [(NG_PNAME, "names", [(N_PNAME, "pname", "string")])])
    (root / "graphs" / "building.json").write_text(json.dumps(building))
    (root / "graphs" / "person.json").write_text(json.dumps(person))
    (root / "resources" / "all" / "all.json").write_text(json.dumps({"business_data": {"resources": resources}}))
    return building, person


def gate(emit):
    work = pathlib.Path(tempfile.mkdtemp(prefix="rm-py-gate-"))

    def run(*argv):
        done = subprocess.run([emit, *map(str, argv)], capture_output=True, text=True)
        if done.returncode != 0:
            raise RuntimeError(f"{emit} {' '.join(map(str, argv))}: {done.stderr[-600:]}")
        return done.stdout.strip()

    building_doc, person_doc = gate_corpus(work / "data", [
        gate_resource(G_BUILDING, B1, "Hall", [
            (NG_OPEN, {N_KIND: gate_text("granary"), N_OWNER: [{"resourceId": P1}]}),
            (NG_SECRET, {N_SECRET: gate_text("zqsecret")})]),
        gate_resource(G_BUILDING, B2, "Byre", [(NG_OPEN, {N_KIND: gate_text("byre")})]),
        gate_resource(G_PERSON, P1, "Ursula", [(NG_PNAME, {N_PNAME: gate_text("Ursula")})]),
    ])
    # The overlay restates the hall's `open` tile (same tile id) and adds a record.
    gate_corpus(work / "over", [
        gate_resource(G_BUILDING, B1, "Hall", [(NG_OPEN, {N_KIND: gate_text("barn")})]),
        gate_resource(G_BUILDING, B3, "Shed", [(NG_OPEN, {N_KIND: gate_text("shed")})]),
    ])
    full, tiered, over = work / "full", work / "tiered", work / "overlay"
    run(work / "data", full)
    run(work / "data", tiered, "--tier", "public", "--exclude-nodegroup", NG_SECRET, "--exclude-model", G_PERSON)
    run(work / "over", over)
    building = ros_madair.Graph(json.dumps(building_doc))
    person = ros_madair.Graph(json.dumps(person_doc))

    def q(g, where=None):
        body = {"model": g.graph_id, "measures": ["select_ids"]}
        if where is not None:
            body["where"] = where
        return json.dumps(body)

    owner = {"has_link": {"path": "owner"}}
    # One directory, as a str and as a path object; what the open established.
    r = must("gate: open one head", lambda: ros_madair.Reader(str(full)))
    must("gate: open a pathlib.Path", lambda: ros_madair.Reader(full).count(q(building), building), lambda v: v == 2)
    must("gate: layer_trust of an unsigned head", lambda: json.loads(r.layer_trust()),
         lambda v: len(v) == 1 and v[0]["trust"] == "unsigned" and v[0]["manifest"] == "present"
         and v[0]["snapshot_id"] and v[0]["signers"] == [] and v[0]["source"] == str(full))
    must("gate: the full head holds the link", lambda: r.count(q(building, owner), building), lambda v: v == 1)

    # A format 7 head: the manifest says so; nothing else is looked at.
    old = work / "format7"
    shutil.copytree(full, old)
    m = json.loads((old / "manifest.json").read_text())
    current = m["format_version"]
    m["format_version"] = 7
    (old / "manifest.json").write_text(json.dumps(m, indent=2))
    refuses("gate: a format 7 head is refused", lambda: ros_madair.Reader(str(old)), "format", "7", str(current))
    refuses("gate: ... also as a layer of a stack", lambda: ros_madair.Reader([str(full), str(old)]), "format")

    # A tampered head: a SIGNED head one of whose files no longer matches its
    # manifest, or with a data file the manifest does not list, is refused under
    # every policy, the permissive default included. (An UNSIGNED head is not
    # judged for integrity at all: with no signature its manifest is evidence
    # of nothing. It opens as "unsigned", which is what a strict policy refuses.)
    signed = work / "signed"
    shutil.copytree(full, signed)
    run("sign", signed, work / "key.json")
    key = run("pubkey", work / "key.json").split()[-1]
    other = run("pubkey", work / "other.json").split()[-1]
    must("gate: a signed head opens under the default policy", lambda: json.loads(ros_madair.Reader(str(signed)).layer_trust()),
         lambda v: v[0]["trust"] == "verified" and v[0]["signers"] == [key])
    bad = work / "tampered"
    shutil.copytree(signed, bad)
    victim = next(bad.glob("tiles_*.parquet"))
    blob = bytearray(victim.read_bytes())
    blob[len(blob) // 2] ^= 0xFF
    victim.write_bytes(bytes(blob))
    refuses("gate: a tampered file is refused", lambda: ros_madair.Reader(str(bad)), "altered")
    refuses("gate: ... also as a layer of a stack", lambda: ros_madair.Reader([str(full), str(bad)]), "altered")
    extra = work / "unlisted"
    shutil.copytree(signed, extra)
    shutil.copy(next(full.glob("tiles_*.parquet")), extra / "tiles_zq-unlisted.parquet")
    refuses("gate: an unlisted data file is refused", lambda: ros_madair.Reader(str(extra)), "tiles_zq-unlisted.parquet")
    stripped = work / "stripped"
    shutil.copytree(bad, stripped)
    (stripped / "attestations.json").unlink()
    must("gate: with its signature removed the same head is merely unsigned (default policy)",
         lambda: json.loads(ros_madair.Reader(str(stripped)).layer_trust()), lambda v: v[0]["trust"] == "unsigned")
    refuses("gate: ... which a strict policy refuses", lambda: ros_madair.Reader(str(stripped), [key]), "unsigned")
    refuses("gate: an empty layer list is refused", lambda: ros_madair.Reader([]))

    # The tiered head: an excluded field and an excluded model are refused BY
    # NAME, and the kept link field holds no link into the excluded model.
    t = must("gate: open the tiered head", lambda: ros_madair.Reader(str(tiered)))
    secret = {"has_value": {"path": "secret"}}
    must("gate: the full head answers on the field", lambda: r.count(q(building, secret), building), lambda v: v == 1)
    for name, reader in (("tiered", t), ("full under tiered", ros_madair.Reader([str(full), str(tiered)])),
                         ("tiered under full", ros_madair.Reader([str(tiered), str(full)]))):
        refuses(f"gate: {name}: an excluded field is refused", lambda: reader.count(q(building, secret), building),
                "denied", "secret", "out of scope for this tier", NG_SECRET)
        refuses(f"gate: {name}: an excluded model is refused", lambda: reader.count(q(person), person),
                "denied", G_PERSON, "out of scope for this tier")
        must(f"gate: {name}: kept fields answer", lambda: reader.count(q(building), building), lambda v: v == 2)
        must(f"gate: {name}: no link into the excluded model",
             lambda: reader.count(q(building, owner), building), lambda v: v == 0)
        must(f"gate: {name}: tiles hold neither the excluded field nor the cut link",
             lambda: reader.resource_tiles(B1),
             lambda v: "zqsecret" not in v and P1 not in v and "granary" in v)

    # A two-layer stack reads composed: the overlay's tile replaces the base's
    # for the same record and field group, and its new record is there.
    s = must("gate: open a two-layer stack", lambda: ros_madair.Reader([str(full), str(over)]))
    must("gate: stack: records of both layers", lambda: sorted(s.resolve(q(building), building)),
         lambda v: v == [B1, B2, B3])
    must("gate: stack: the upper layer's value", lambda: s.resource_tiles(B1),
         lambda v: "barn" in v and "granary" not in v)
    must("gate: stack: the base alone still says otherwise", lambda: r.resource_tiles(B1), lambda v: "granary" in v)
    must("gate: stack: the base's other field group is still there", lambda: s.resource_tiles(B1),
         lambda v: "zqsecret" in v)
    must("gate: stack: hydrate", lambda: json.loads(s.hydrate(B1, building)), lambda v: "barn" in json.dumps(v))
    must("gate: stack: layer_trust has an entry per layer", lambda: json.loads(s.layer_trust()),
         lambda v: [x["source"] for x in v] == [str(full), str(over)])

    # The strict policy: unsigned is refused; signed by a pinned key opens.
    refuses("gate: strict, nothing pinned: refused", lambda: ros_madair.Reader(str(full), []))
    refuses("gate: a pinned signer that is not a key", lambda: ros_madair.Reader(str(full), ["not-a-key"]), "not-a-key")
    must("gate: strict, signed by the pinned key", lambda: json.loads(ros_madair.Reader(str(signed), [key]).layer_trust()),
         lambda v: v[0]["trust"] == "verified" and v[0]["signers"] == [key])
    must("gate: keyword form", lambda: ros_madair.Reader(str(signed), pinned_signers=[other, key]).count(q(building), building),
         lambda v: v == 2)
    refuses("gate: strict, signed by another key", lambda: ros_madair.Reader(str(signed), [other]))
    refuses("gate: strict, an unsigned head", lambda: ros_madair.Reader(str(full), [key]))
    refuses("gate: strict, an unsigned layer under a signed one", lambda: ros_madair.Reader([str(full), str(signed)], [key]))
    shutil.rmtree(work, ignore_errors=True)


if a.emit:
    try:
        gate(a.emit)
    except Exception as e:  # noqa: BLE001
        failed.append("gate")
        print("FAIL gate ->", type(e).__name__, str(e)[:600])
else:
    print("skip  the gate checks (format version, tamper, tier, layers, policy): pass --emit <ros-madair-emit>")
print("FAILED: " + ", ".join(failed) if failed else "all passed")
sys.exit(1 if failed else 0)

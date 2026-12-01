#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Smoke test of the `ros_madair` Python module against an emitted head.

The crate is a `cdylib` built with pyo3's `extension-module`, so it has no Rust
tests (they could not link). This drives the built module instead:

    cargo build --release -j2 -p ros-madair-python
    mkdir -p /tmp/rm-py && cp target/release/libros_madair.so /tmp/rm-py/ros_madair.abi3.so
    python3 -I crates/ros-madair-python/tests/smoke.py /tmp/rm-py <head dir> <graph.json> \
        [--date ALIAS] [--text WORD] [--link ALIAS]

(`maturin develop -m crates/ros-madair-python/Cargo.toml` installs the same
module into the active environment; then pass `-` as the module directory.)

<graph.json> is the model the head was emitted from. Exits 1 if a call that
must work fails. `--date` / `--text` / `--link` name a date-or-edtf field, a
word of the head's text index and a link field, to exercise those leaves of the
query IR; each is skipped when not given.
"""
import argparse
import json
import os
import sys

ap = argparse.ArgumentParser()
ap.add_argument("module_dir")
ap.add_argument("head")
ap.add_argument("graph")
ap.add_argument("--date")
ap.add_argument("--text")
ap.add_argument("--link")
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


def refuses(name, fn):
    try:
        fn()
    except ValueError as e:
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
print("FAILED: " + ", ".join(failed) if failed else "all passed")
sys.exit(1 if failed else 0)

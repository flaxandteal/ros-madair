#!/usr/bin/env python3
"""audit.py [full] : the final state of each player's memory layer, read from its journal
(snapshot after scene 6). Live facts = `fact` lines not later named by a `forget` line."""
import sys, os, json, collections
import harness as H
FULL = len(sys.argv) > 1
for p in ("wren", "corvin", "isolde"):
    d = os.path.join(H.OUT, H.SUITE + "-snapshots", "s6", "rm-" + p, "memory")
    live, ops = collections.OrderedDict(), collections.Counter()
    for l in open(os.path.join(d, "journal.jsonl")):
        j = json.loads(l)
        ops[j["op"]] += 1
        if j["op"] == "fact":
            live[j["tile_id"]] = j
        elif j["op"] == "forget":
            for t in ([j.get("tile_id")] if j.get("tile_id") else j.get("tiles", j.get("tile_ids", []))):
                live.pop(t, None)
    recs = collections.OrderedDict()
    text_chars = struct_vals = text_facts = 0
    kinds = collections.Counter()
    for t, j in live.items():
        name = (j.get("header") or {}).get("name", j["resource_id"][:8])
        new = bool((j.get("header") or {}).get("new") or j.get("new_record"))
        for f, v in (j.get("shown") or {}).items():
            if isinstance(v, str) and f in ("description", "when", "status", "left_off", "threads", "bond", "omen", "played_on", "created_when", "name", "hex", "attacks", "entries"):
                if f in ("hex",):
                    struct_vals += 1; kinds["string (short, a real field)"] += 1
                else:
                    text_chars += len(v); text_facts += 1; kinds["free text in " + f] += 1
            else:
                struct_vals += 1
                kinds["link" if isinstance(v, (dict, list)) else "date" if isinstance(v, str) else "number/bool"] += 1
            recs.setdefault((j["graph_id"][:8], name), []).append((f, v, j.get("note")))
    notes = sum(len(j.get("note") or "") for j in live.values())
    # a record the player made keeps the description given at creation as its DESCRIPTOR (journal
    # header), not as a field: prose that `remember list` does not show
    made = {j["resource_id"]: (j.get("header") or {}) for j in live.values() if (j.get("header") or {}).get("created")}
    print("\n   records made by the player: %d; with a descriptor text: %d (%d chars)" % (
        len(made), sum(1 for h in made.values() if h.get("description")), sum(len(h.get("description") or "") for h in made.values())))
    print("\n== %s: journal %s; live facts %d on %d records; structured values %d; free-text facts %d (%d chars); note chars %d; kinds %s" % (
        p, dict(ops), len(live), len(recs), struct_vals, text_facts, text_chars, notes, dict(kinds)))
    for (g, name), fs in recs.items():
        if FULL:
            print("  [%s] %s" % (g, name))
            for f, v, n in fs:
                vv = v if isinstance(v, (str, int, float, bool)) else json.dumps(v, ensure_ascii=False)
                print("      %s = %s%s" % (f, str(vv)[:700], ("   {note: %s}" % n[:120]) if n else ""))
        else:
            print("  [%s] %s: %s" % (g, name, ", ".join(sorted(set(f for f, _, _ in fs)))))

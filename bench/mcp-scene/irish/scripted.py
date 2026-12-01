#!/usr/bin/env python3
"""Scripted probe, NO model in the loop: each inflected/mutated form the
questions use is sent (a) as written, (b) as a rule-demutated form (computed
HERE, not in the server: what a resolver-side demutation rule would send),
(c) as [as written, dictionary form] (what the hint asks for). Says which finds
the target. Writes runs/scripted/probe.json and prints a markdown table."""
import json, subprocess, re, os, sys, unicodedata
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = ROOT + "/bin/ros-madair-mcp"
ARGS = ["--layer", ROOT + "/heads/full", "--layer", ROOT + "/heads/player", "--graphs", ROOT + "/input/graphs", "--lang", "ga"]

def call(tool, arguments):
    msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}]
    p = subprocess.run([BIN] + ARGS, input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True)
    for line in p.stdout.splitlines():
        d = json.loads(line)
        if d.get("id") == 2:
            t = d["result"]["content"][0]["text"]
            try: return json.loads(t), len(t.encode())
            except Exception: return {"error": t}, len(t.encode())

V = "aeiouáéíóú"
def demut_word(w):
    """Undo an initial mutation by rule (eclipsis, lenition, h-/t-/n- before a vowel). Crude on purpose."""
    lw = w.lower()
    for pre, base in (("bhf", "f"), ("mb", "b"), ("gc", "c"), ("nd", "d"), ("ng", "g"), ("bp", "p"), ("dt", "t")):
        if lw.startswith(pre):
            return w[len(pre) - 1:] if pre != "bhf" else w[2:]
    for pre in ("n-", "t-", "h-"):
        if lw.startswith(pre): return w[2:]
    if len(w) > 1 and lw[0] in "nth" and w[1].isupper() and lw[1] in V: return w[1:]       # nÉ, tU, hÉ
    if len(w) > 2 and lw[0] == "h" and lw[1] in V: return w[1:]                             # hóstóirí
    if len(w) > 2 and lw[0] == "t" and lw[1] == "s": return w[1:]                             # tSráid
    if len(w) > 2 and lw[1] == "h" and lw[0] in "bcdfgmpst": return w[0] + w[2:]             # lenition
    return w
def demut(s): return " ".join(demut_word(w) for w in s.split())

# (label, kind, as written, dictionary form, target name or None)
P = "Duine"
ITEMS = [
 ("C2 beirt Bhrannoc", "find", "Bhrannoc", "Brannoc", "Brannoc Mac Dara"),
 ("C3 fán Eascann Órga", "find", "Eascann Órga", "An Eascann Órga", "An Eascann Órga"),
 ("C4 roimh Dhó Thúr Chaeil", "find", "Dhó Thúr Chaeil", "Dó Thúr Chaeil", "Dó Thúr Chaeil"),
 ("C5 Dáil na bhFarantóirí", "find", "Dáil na bhFarantóirí", "Dáil na bhFarantóirí", "Dáil na bhFarantóirí"),
 ("C8 an Eascann", "find", "an Eascann", "Eascann", "Isolda Ní Mharra"),
 ("C9 na hóstóirí", "term:role", "hóstóirí", "óstóir", "Óstóir"),
 ("C10 na túir", "term:kind", "túir", "túr", "Túr"),
 ("C11 na Farantóirí", "find", "na Farantóirí", "Na Farantóirí", "Na Farantóirí"),
 ("C14 i mBaile an Locha", "find", "mBaile an Locha", "Baile an Locha", "Baile an Locha"),
 ("C15 maor Thúr Chaeil", "find", "Thúr Chaeil", "Túr Chaeil", "Túr Chaeil"),
 ("C16 ceird Mhaera Ní Tholainn", "find", "Mhaera Ní Tholainn", "Maera Ní Tholainn", "Maera Ní Tholainn"),
 ("M2 i dTúr Chaeil", "find", "dTúr Chaeil", "Túr Chaeil", "Túr Chaeil"),
 ("M5 de na gaibhne", "term:role", "gaibhne", "gabha", "Gabha"),
 ("extra: vocative a Bhrannoic Uí Riada", "find", "a Bhrannoic Uí Riada", "Brannoc Ó Riada", "Brannoc Ó Riada"),
 ("extra: genitive teach Dhunmóir Uí Eala", "find", "Dhunmóir Uí Eala", "Dunmór Ó hEala", "Dunmór Ó hEala"),
 ("extra: genitive na hEascainne Órga", "find", "na hEascainne Órga", "An Eascann Órga", "An Eascann Órga"),
 ("extra: genitive na Faire Léithe", "find", "na Faire Léithe", "An Fhaire Liath", "An Fhaire Liath"),
 ("extra: ag an Fhaire Liath", "find", "Fhaire Liath", "Faire Liath", "An Fhaire Liath"),
 ("C6 fá theitheadh (rule text has 'teitheadh')", "text:Riail", "theitheadh", "teitheadh", "Meanma"),
 ("C7 le harm (text has 'arm')", "text:Riail", "harm", "arm", "Dhá Arm"),
 ("C7 i ngach láimh (text has 'lámh')", "text:Riail", "láimh", "lámh", "Dhá Arm"),
 ("C17 ag cuartú claímh (text has 'claíomh')", "text:Duine", "claímh", "claíomh", "Maera Ní Tholainn"),
 ("C19 phióga (text has 'phióg')", "text:Áit", "phióga", "pióg", "An Eascann Órga"),
 ("C19 eascann, gen. pl. (text has 'eascainne')", "text:Áit", "eascann", "eascann", "An Eascann Órga"),
 ("C18 an oíche a dódh é (text has 'dódh')", "text:Duine", "dódh", "dóigh", "Isolda Ní Mharra"),
 ("C20 ag an áth (text has 'Áth', 'átha')", "text:Duine", "áth", "áth", "Brannoc Mac Dara"),
 ("extra: who is mentioned with Brannoc (text has 'Bhrannoc', 'Bhrannoic')", "text:Duine", "Brannoc", "Brannoc", "Maera Ní Tholainn"),
 ("extra: the inn in a person's description (text has 'hEascainne')", "text:Duine", "Eascann", "eascann", "Brannoc Ó Riada"),
 ("extra: garastúin (text has 'garastún')", "text:Áit", "garastúin", "garastún", "An Fhaire Liath"),
]

def probe(kind, form):
    if kind == "find":
        v, n = call("find", {"name": form})
        names = [c.get("name") for c in v.get("candidates", [])]
        byname = [c.get("name") for c in v.get("candidates", []) if c.get("match") in ("name", "alias", "name-part")]
        return {"status": v.get("status"), "names": names, "by_name": byname, "used": v.get("used"), "bytes": n}
    if kind.startswith("term:"):
        field = kind[5:]
        model = "Duine" if field == "role" else "Áit"
        v, n = call("query", {"model": model, "where": {"concept": {"path": field, "value": {"guess": form}}}})
        if v.get("status") == "needs_choice":
            return {"status": "needs_choice:" + v["needs_choice"][0]["status"], "names": [], "bytes": n}
        slot = [s for s in v.get("resolved_as", {}).get("slots", []) if s["slot"].endswith("value")]
        return {"status": "resolved", "names": [s.get("label") for s in slot], "used": slot[0].get("used") if slot else None, "bytes": n}
    model = kind[5:]
    v, n = call("query", {"model": model, "text": form})
    return {"status": f"count {v.get('count')}", "names": [r.get("name") for r in v.get("results", [])], "bytes": n}

def hit(kind, r, target):
    if kind == "find":
        return r["status"] == "unique" and r["names"][:1] == [target] or (kind == "find" and target in r.get("by_name", []) and r["status"] == "candidates" and "part")
    return target in r["names"]

rows = []
for label, kind, written, base, target in ITEMS:
    dm = demut(written)
    a = probe(kind, written)
    b = probe(kind, dm) if dm != written else a
    c = probe(kind, [written, base] if written != base else written)
    rows.append({"item": label, "kind": kind, "written": written, "demutated": dm, "base": base, "target": target,
                 "as_written": a, "demut": b, "list": c,
                 "hit_written": bool(hit(kind, a, target)), "hit_demut": bool(hit(kind, b, target)), "hit_list": bool(hit(kind, c, target))})
json.dump(rows, open(ROOT + "/runs/scripted/probe.json", "w"), ensure_ascii=False, indent=1)
def cell(r, k, h):
    x = r[k]
    return ("**hit**" if r[h] else "miss") + f" ({x['status']}" + (f", used \"{x['used']}\"" if x.get("used") else "") + ")"
print("| form in the question | channel | as written | demutated by rule | [as written, dictionary form] |")
print("|---|---|---|---|---|")
for r in rows:
    print(f"| {r['item']}: `{r['written']}` → `{r['base']}` | {r['kind']} | {cell(r,'as_written','hit_written')} | `{r['demutated']}`: {cell(r,'demut','hit_demut')} | {cell(r,'list','hit_list')} |")
n = len(rows)
print(f"\nhits: as written {sum(r['hit_written'] for r in rows)}/{n}; demutated {sum(r['hit_demut'] for r in rows)}/{n}; list {sum(r['hit_list'] for r in rows)}/{n}")

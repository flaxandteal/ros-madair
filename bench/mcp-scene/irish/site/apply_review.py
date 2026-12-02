#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Apply a reviewer's export from the review site ("Export review (JSON)") to the sources.

    apply_review.py <irish-review.json> [--dry-run] [--src <english input> --out <dir>]
                    [--irish <dir of make_world.py>] [--page <dir of ui-strings.json>]

Each item of the export is keyed by a stable string id and carries `was`, the draft
the reviewer was looking at. By id:

  model/… field/… collection/… concept/… record/… string/… account/…
        -> corrections.json beside make_world.py (which applies it over its tables)
  question/<C1…M6>   -> the question's line in game-ga.tmpl and game-ga-nodump.tmpl
  ui/<key>           -> page/ui-strings.json
  sample/<run>/<q>   -> kept in corrections.json under "samples" (a player's answer is
                        a record of a run: nothing to rewrite)

A correction whose `was` is no longer the current draft is STALE: it is reported and
not applied, and the exit status is 1. "Right" marks are recorded too (the string
then shows as reviewed instead of doubted). With --src and --out the Irish world is
regenerated afterwards (make_world.py <src> <out>); rebuild the site with build.sh.

A corrected NAME is not propagated into the sentences that use it: every other
draft, question and sample that still contains the old form is listed, for a person
to decide (the old form may be a different case of the word).
"""
import argparse, importlib.util, json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("export")
    ap.add_argument("--irish", default=os.path.dirname(HERE))
    ap.add_argument("--page", default=os.path.join(HERE, "page"))
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--src"); ap.add_argument("--out")
    a = ap.parse_args()

    doc = json.load(open(a.export, encoding="utf-8"))
    if doc.get("format") != "rm-irish-review/1":
        sys.exit(f"{a.export}: not a review export (format {doc.get('format')!r})")
    spec = importlib.util.spec_from_file_location("make_world", os.path.join(a.irish, "make_world.py"))
    mw = importlib.util.module_from_spec(spec); spec.loader.exec_module(mw)

    cpath = os.path.join(a.irish, "corrections.json")
    corr = json.load(open(cpath, encoding="utf-8")) if os.path.exists(cpath) else {"format": 1, "strings": {}, "samples": {}}
    corr.setdefault("strings", {}); corr.setdefault("samples", {})
    upath = os.path.join(a.page, "ui-strings.json")
    ui = json.load(open(upath, encoding="utf-8"))
    tmpl_paths = [os.path.join(a.irish, f) for f in ("game-ga.tmpl", "game-ga-nodump.tmpl")]
    tmpls = {p: open(p, encoding="utf-8").read() for p in tmpl_paths}

    def question(q):
        m = re.search(rf"^{re.escape(q)}\. (.*)$", tmpls[tmpl_paths[0]], flags=re.M)
        return m.group(1).strip() if m else None

    def effective(sid):
        """The draft as the world is built now: a correction already on file, else the table's."""
        return corr["strings"].get(sid, {}).get("ga") or mw.draft(sid)

    applied, marked, stale, unknown, changed = [], [], [], [], []
    for sid, r in sorted(doc.get("items", {}).items()):
        kind = sid.split("/")[0]
        new = (r.get("ga") or "").strip() or None
        meta = {k: v for k, v in (("status", r.get("status") or ("change" if new else "ok")), ("note", r.get("note") or ""),
                                  ("reviewer", doc.get("reviewer") or ""), ("updated", r.get("updated") or "")) if v}
        if kind == "sample":
            corr["samples"][sid] = {**meta, **({"ga": new} if new else {}), "was": r.get("was")}
            marked.append(sid)
            continue
        try:
            cur = ui[sid[3:]]["ga"] if kind == "ui" else question(sid[9:]) if kind == "question" else effective(sid)
        except (KeyError, ValueError, IndexError):
            cur = None
        if cur is None:
            unknown.append(sid)
            continue
        if new and new != cur and r.get("was") is not None and r["was"] != cur:
            stale.append((sid, r["was"], cur))
            continue
        if kind == "ui":
            e = ui[sid[3:]]
            if new and new != cur:
                e["ga"] = new; applied.append(sid); changed.append((sid, cur, new))
            e.pop("doubt", None); e["reviewed"] = meta
        elif kind == "question":
            if new and new != cur:
                for p in tmpl_paths:
                    tmpls[p], n = re.subn(rf"^({re.escape(sid[9:])}\. ).*$", lambda m: m.group(1) + new, tmpls[p], count=1, flags=re.M)
                    if n != 1:
                        sys.exit(f"{p}: no line for {sid[9:]}")
                applied.append(sid); changed.append((sid, cur, new))
            corr.setdefault("questions", {})[sid] = {**meta, **({"ga": new, "was": cur} if new and new != cur else {})}
        else:
            prev = corr["strings"].get(sid, {})
            entry = {**meta, "was": prev.get("was", mw.draft(sid))}     # `was` stays the TABLE's draft: what make_world checks
            if new and new != mw.draft(sid):
                entry["ga"] = new
            elif prev.get("ga") and not new:
                entry["ga"] = prev["ga"]
            if new and new != cur:
                applied.append(sid); changed.append((sid, cur, new))
            corr["strings"][sid] = entry
        if sid not in applied:
            marked.append(sid)

    # Where else the old form of a changed string still stands.
    cascade = []
    world = {}
    for kind, table in (("model", mw.MODELS), ("field", mw.FIELDS), ("collection", mw.COLLECTIONS), ("concept", mw.CONCEPTS)):
        for k in table:
            world[f"{kind}/{k}"] = None
    for k, (_, _, alts, note) in mw.CONCEPTS.items():
        for alt in alts:
            world[f"concept/{k}/alt/{alt[0]}"] = None
        if note:
            world[f"concept/{k}/note"] = None
    for slug, recs in mw.RECORDS.items():
        for nn, row in recs.items():
            world[f"record/{slug}/{nn}/name"] = None
            if row[4]:
                world[f"record/{slug}/{nn}/description"] = None
    for en in mw.STRINGS:
        world[mw.sid_string(en)] = None
    for nn in mw.NEW_ACCOUNTS:
        world[f"account/event/{nn}"] = None
    texts = {sid: effective(sid) for sid in world}
    texts.update({f"question/{q}": t for q, t in re.findall(r"^([CM]\d+)\. (.*)$", tmpls[tmpl_paths[0]], flags=re.M)})
    for sid, old, new in changed:
        if len(old) < 4 or sid.startswith(("ui/", "question/")):
            continue
        for other, text in texts.items():
            if other != sid and old.lower() in text.lower() and new.lower() not in text.lower():
                cascade.append((sid, old, other, text))

    print(f"{a.export}: {len(doc.get('items', {}))} items from {doc.get('reviewer') or 'an unnamed reviewer'}")
    print(f"  corrections applied: {len(applied)}" + "".join(f"\n    {s}: {o!r} -> {n!r}" for s, o, n in changed))
    print(f"  marked without a change (right, or a note only): {len(marked)}")
    for sid, was, cur in stale:
        print(f"  STALE, not applied: {sid}: reviewed {was!r}, the draft is now {cur!r}")
    for sid in unknown:
        print(f"  UNKNOWN id, not applied: {sid}")
    if cascade:
        print("  the old form still stands in (not changed; decide each):")
        for sid, old, other, text in cascade:
            print(f"    {old!r} (from {sid}) in {other}: {text}")
    if a.dry_run:
        print("dry run: nothing written")
        return 1 if stale or unknown else 0
    json.dump(corr, open(cpath, "w", encoding="utf-8"), ensure_ascii=False, indent=1, sort_keys=True)
    json.dump(ui, open(upath, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    for p, t in tmpls.items():
        open(p, "w", encoding="utf-8").write(t)
    print(f"written: {cpath}, {upath}, {', '.join(os.path.basename(p) for p in tmpl_paths)}")
    if a.src and a.out:
        r = subprocess.run([sys.executable, os.path.join(a.irish, "make_world.py"), a.src, a.out], text=True, capture_output=True)
        print(r.stdout.strip() or r.stderr.strip())
        if r.returncode:
            return r.returncode
    return 1 if stale or unknown else 0


sys.exit(main())

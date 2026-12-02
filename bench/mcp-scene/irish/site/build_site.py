#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Build the bilingual review site: a static directory for a GitHub Pages project path.

    build_site.py --src <english world input> --data <rm-bench-data/irish-blind>
                  --emit <ros-madair-emit> --tools <node_modules with esbuild, @duckdb/node-api>
                  --duckdb-wasm <@duckdb/duckdb-wasm package dir> --alizarin <alizarin npm package dir>
                  --parquet-ext <parquet.duckdb_extension.wasm> --ext-version v1.5.4
                  [--pkg crates/ros-madair-wasm/pkg] [--out <data>/site] [--work <data>/site-build]

What it does, in order:
 1. `make_world.py --bilingual` -> <work>/bilingual/input and every string with its id.
 2. Emits ONE bilingual world twice: the full head, and the player tier.
 3. `ros-madair-emit tier-graph` -> the graphs the player view is given.
 4. Splits the review strings: those that belong only to withheld content go under keeper/.
 5. Reads the questions (the prompt template) and their notes and the players' samples (REVIEW.md).
 6. Lays out the site: page sources, the wasm packages, duckdb-wasm (bundled once with
    esbuild; the page itself is not bundled), the heads, the data files, .nojekyll.
 7. Absence scan: nothing outside keeper/ may hold a withheld name, phrase or id, in the
    raw bytes or in the decoded Parquet rows. A hit fails the build.

Nothing here pushes or deploys.
"""
import argparse, hashlib, json, os, re, shutil, subprocess, sys, datetime

HERE = os.path.dirname(os.path.abspath(__file__))
IRISH = os.path.dirname(HERE)
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))

EXCLUDED_MODEL = "b6000000-0000-4000-8000-0000000000a0"
# The fixture's player tier cuts the model above and Person / Secret Notes (b17…):
# these are the tier's own flags, and all this build passes.
EXCLUDED_NODEGROUPS = ["b1700000-0000-4000-8000-00000000000a"]
# Person / Handler (b16…) is a link INTO the excluded model, and declares no
# other target. The tier's link cut removes every value of it, its tiles and
# (in `tier-graph`) the field itself, so nothing of it is in the player head or
# the player graph. This build used to add `--exclude-nodegroup b16…` to get
# that (docs/design/bilingual.md, "the tier"); it no longer does. The nodegroup
# is listed here only so that the scan still looks for its ids and the review
# table still files its strings as withheld.
LINK_CUT_NODEGROUPS = ["b1600000-0000-4000-8000-00000000000a"]
WITHHELD_ID_PREFIXES = (["66000000-0000-4000-8000-", EXCLUDED_MODEL[:8] + "-"]
                        + [n[:8] + "-" for n in EXCLUDED_NODEGROUPS + LINK_CUT_NODEGROUPS])
# crates/ros-madair-mcp/tests/support/scene_world.rs WITHHELD, and the Irish of each.
WITHHELD_WORDS = ["sable", "wren", "pedlar", "saltpetre", "dreoilín", "mangaire", "sailpítir", "smuigleáil"]


def run(cmd, **kw):
    r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, **kw)
    if r.returncode != 0:
        sys.exit(f"FAILED ({r.returncode}): {' '.join(map(str, cmd))}\n{r.stdout[-3000:]}")
    return r.stdout


def copy(src, dst):
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copyfile(src, dst)


def parse_review_md(path):
    """Section 2 (the questions' meaning and doubts) and section 3 (the samples)."""
    text = open(path, encoding="utf-8").read()
    s2 = text[text.index("## 2. "):text.index("## 3. ")]
    s3 = text[text.index("## 3. "):]
    notes = {}
    for line in s2.splitlines():
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
        if len(cells) == 4 and re.fullmatch(r"[CM]\d+", cells[0]):
            notes[cells[0]] = {"ga": cells[1], "meant": cells[2], "doubt": cells[3].strip("*")}
    impression = [re.sub(r"\s+", " ", m).strip() for m in re.findall(r"^- (\*\*(?:Sonnet|Haiku).*?|Nobody.*?)(?=\n- |\n\n)", s3, flags=re.S | re.M)]
    runs = []
    for block in re.split(r"^### ", s3, flags=re.M)[1:]:
        name, _, body = block.partition("\n")
        name = name.strip()
        items = [{"id": f"sample/{name}/{q}", "group": "samples", "q": q, "source": notes.get(q, {}).get("meant", ""), "ga": t.strip(), "doubt": ""}
                 for q, t in re.findall(r"^- \*\*([CM]\d+)\*\* (.*)$", body, flags=re.M)]
        runs.append({"run": name, "model": ("Claude Haiku" if name.endswith("-h") else "Claude Sonnet") + (", base-form hint on" if name.startswith("on") else ", hint off"), "items": items})
    return notes, impression, runs


def main():
    ap = argparse.ArgumentParser()
    for a in ("src", "data", "emit", "tools", "duckdb-wasm", "alizarin", "parquet-ext"):
        ap.add_argument("--" + a, required=True)
    ap.add_argument("--ext-version", default="v1.5.4")
    ap.add_argument("--pkg", default=os.path.join(REPO, "crates", "ros-madair-wasm", "pkg"))
    ap.add_argument("--out"); ap.add_argument("--work")
    ap.add_argument("--page", default=os.path.join(HERE, "page"), help="page sources (apply_review.py's tests point this at a copy)")
    ap.add_argument("--irish", default=IRISH, help="the directory holding make_world.py and the prompt templates")
    a = ap.parse_args()
    out = os.path.abspath(a.out or os.path.join(a.data, "site"))
    work = os.path.abspath(a.work or os.path.join(a.data, "site-build"))
    bi = os.path.join(work, "bilingual")
    for d in (out, bi):
        if os.path.isdir(d):
            shutil.rmtree(d)
    os.makedirs(bi)

    # 1. the bilingual input
    print(run([sys.executable, os.path.join(a.irish, "make_world.py"), a.src, bi, "--bilingual",
               "--strings-json", os.path.join(bi, "strings.json")]).strip())
    world = json.load(open(os.path.join(bi, "strings.json"), encoding="utf-8"))

    # 2. the heads
    inp = os.path.join(bi, "input")
    tier = ["--tier", "player", "--exclude-model", EXCLUDED_MODEL] + [x for n in EXCLUDED_NODEGROUPS for x in ("--exclude-nodegroup", n)]
    heads = {"keeper": os.path.join(bi, "heads", "full"), "player": os.path.join(bi, "heads", "player")}
    open(os.path.join(work, "emit-full.log"), "w").write(run([a.emit, inp, heads["keeper"], "--text-all-strings"]))
    open(os.path.join(work, "emit-player.log"), "w").write(run([a.emit, inp, heads["player"], "--text-all-strings"] + tier))

    # 3. the graphs each view is given
    views = {}
    for view, head in heads.items():
        gdir = os.path.join(out, view, "graphs")
        os.makedirs(gdir)
        graphs = []
        for fn in sorted(os.listdir(os.path.join(inp, "graphs"))):
            if view == "player":
                if fn.startswith(EXCLUDED_MODEL):
                    continue
                run([a.emit, "tier-graph", os.path.join(inp, "graphs", fn), os.path.join(gdir, fn)] + tier[2:])
            else:
                copy(os.path.join(inp, "graphs", fn), os.path.join(gdir, fn))
            graphs.append(fn)
        files = sorted(f for f in os.listdir(head) if f.endswith(".parquet"))
        for f in files + ["manifest.json"]:
            copy(os.path.join(head, f), os.path.join(out, view, "head", f))
        m = json.load(open(os.path.join(head, "manifest.json")))
        views[view] = {"files": files, "graphs": graphs, "snapshot_id": m["snapshot_id"], "format_version": m["format_version"],
                       "signed": os.path.exists(os.path.join(head, "attestations.json"))}

    # 4. the review strings, split by tier
    cut_ng = set(EXCLUDED_NODEGROUPS + LINK_CUT_NODEGROUPS)

    def cut(w):
        if "fields" in w:
            return all(cut(f) for f in w["fields"])
        return w.get("graph") == EXCLUDED_MODEL or w.get("nodegroup") in cut_ng
    rule_graph = "b5000000-0000-4000-8000-0000000000a0"
    for s in world["strings"]:
        s["withheld"] = bool(s["where"]) and all(cut(w) for w in s["where"])
        kind = s["id"].split("/")[0]
        res = next((w for w in s["where"] if w.get("resource")), None)
        s["group"] = ("schema" if kind in ("model", "field") else "vocabulary" if kind in ("collection", "concept")
                      else "rules" if res and res["graph"] == rule_graph else f"record:{res['resource']}" if res else "records")
    player_strings = [s for s in world["strings"] if not s["withheld"]]
    for s in player_strings:   # a string used on both sides of the cut: the player view is told only of its own side
        s["where"] = [({"fields": [f for f in w["fields"] if not cut(f)]} if "fields" in w else w) for w in s["where"] if not cut(w)]
    keeper_strings = [s for s in world["strings"] if s["withheld"]]

    # 5. questions and samples
    notes, impression, runs = parse_review_md(os.path.join(a.data, "REVIEW.md"))
    tmpl = open(os.path.join(a.irish, "game-ga.tmpl"), encoding="utf-8").read()
    questions = []
    for q, text in re.findall(r"^([CM]\d+)\. (.*)$", tmpl, flags=re.M):
        n = notes.get(q, {})
        questions.append({"id": f"question/{q}", "group": "questions", "source": n.get("meant", ""), "meant": n.get("meant", ""),
                          "ga": text.strip(), "doubt": n.get("doubt", "")})
    assert len(questions) == 26, len(questions)

    # 6. the site
    for f in ("index.html", "app.css", "app.js", "engine.js"):
        copy(os.path.join(a.page, f), os.path.join(out, f))
    ui = json.load(open(os.path.join(a.page, "ui-strings.json"), encoding="utf-8"))
    for f in ("ros_madair_wasm.js", "ros_madair_wasm_bg.wasm"):
        copy(os.path.join(a.pkg, f), os.path.join(out, "pkg", f))
    dist = os.path.join(a.duckdb_wasm, "dist")
    for f in ("duckdb-browser-eh.worker.js", "duckdb-eh.wasm"):
        copy(os.path.join(dist, f), os.path.join(out, "vendor", "duckdb", f))
    run(["node", "-e", """
const { createRequire } = require('node:module'); const path = require('node:path');
const [tools, dist, outfile] = process.argv.slice(1);
createRequire(path.join(path.resolve(tools), 'x.js'))('esbuild').build({
  entryPoints: [path.join(dist, 'duckdb-browser.mjs')], bundle: true, format: 'esm', platform: 'browser', minify: true,
  outfile, logLevel: 'warning', nodePaths: [path.dirname(path.dirname(path.dirname(dist)))],
}).catch(e => { console.error(e); process.exit(1); });
""", a.tools, dist, os.path.join(out, "vendor", "duckdb", "duckdb.bundle.js")])
    copy(a.parquet_ext, os.path.join(out, "vendor", "ext", a.ext_version, "wasm_eh", "parquet.duckdb_extension.wasm"))
    adist = os.path.join(a.alizarin, "dist")
    main_js = re.search(r'from "\./(main-[^"]+\.js)"', open(os.path.join(adist, "alizarin.js")).read()).group(1)
    for f in ("alizarin.js", main_js, "alizarin_bg.wasm"):
        copy(os.path.join(adist, f), os.path.join(out, "vendor", "alizarin", f))
    copy(os.path.join(a.alizarin, "LICENSE.txt"), os.path.join(out, "vendor", "alizarin", "LICENSE.txt"))

    def dump(rel, obj):
        p = os.path.join(out, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        json.dump(obj, open(p, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    dump("data/strings.json", player_strings)
    dump("keeper/strings.json", keeper_strings)
    dump("data/questions.json", questions)
    dump("data/samples.json", {"impression": impression, "runs": runs})
    dump("data/ui.json", ui)
    open(os.path.join(out, ".nojekyll"), "w").close()
    pj = lambda p: json.load(open(os.path.join(p, "package.json")))
    commit = run(["git", "-C", REPO, "rev-parse", "--short", "HEAD"]).strip()
    dirty = bool(run(["git", "-C", REPO, "status", "--porcelain", "--untracked-files=no"]).strip())
    dump("keeper/view.json", views["keeper"])   # its file list names the excluded model: not in site.json
    site = {"views": {"player": views["player"]}, "withheld_strings": len(keeper_strings),
            "build": {"commit": commit + ("+local changes" if dirty else ""), "date": datetime.date.today().isoformat(),
                      "duckdb_wasm": pj(a.duckdb_wasm)["version"], "ros_madair": pj(a.pkg)["version"], "alizarin": pj(a.alizarin)["version"],
                      }}
    json.dump({"tier_flags": tier}, open(os.path.join(work, "tier-flags.json"), "w"))
    dump("site.json", site)

    # 7. absence scan
    phrases = set(WITHHELD_WORDS)
    for s in keeper_strings:
        phrases.add(s["source"].replace("NEW: ", "").lower()); phrases.add(s["ga"].lower())
        if s["id"].startswith("record/") and s["id"].endswith("/name"):
            phrases.update(w.lower() for w in re.findall(r"\w{4,}", s["source"] + " " + s["ga"]))
    kept_text = " \n ".join(f"{s['source']} \n {s['ga']}" for s in player_strings).lower()
    phrases = sorted(p for p in phrases if p and not re.search(r"(?<!\w)" + re.escape(p) + r"(?!\w)", kept_text))
    scanned, hits = [], []
    for root, _, files in os.walk(out):
        rel = os.path.relpath(root, out)
        if rel.split(os.sep)[0] in ("keeper", "vendor", "pkg"):
            continue
        for f in files:
            p = os.path.join(root, f)
            relp = os.path.relpath(p, out)
            text = open(p, "rb").read().decode("utf-8", "ignore").lower()
            scanned.append(relp)
            for t in phrases:
                if re.search(r"(?<!\w)" + re.escape(t) + r"(?!\w)", text):
                    hits.append((relp, t))
            if relp != os.path.join("player", "head", "manifest.json"):   # its tier block names the cut ids, by design
                hits += [(relp, t) for t in WITHHELD_ID_PREFIXES if t in text]
    decoded = run(["node", os.path.join(HERE, "scan_absence.mjs"), a.tools, os.path.join(out, "player", "head"),
                   json.dumps({"phrases": phrases, "ids": WITHHELD_ID_PREFIXES}, ensure_ascii=False)])
    d = json.loads(decoded)
    hits += [(h["file"], h["term"]) for h in d["hits"]]
    scan = {"terms": phrases, "ids": WITHHELD_ID_PREFIXES, "files_scanned_raw": len(scanned),
            "parquet_files_decoded": d["files"], "parquet_values_decoded": d["values"], "hits": hits,
            "not_scanned": "keeper/ (the full head, labelled), vendor/ and pkg/ (third-party engine files, no world data)"}
    json.dump(scan, open(os.path.join(work, "absence-scan.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    if hits:
        sys.exit("ABSENCE SCAN FAILED: " + json.dumps(hits, ensure_ascii=False))
    print(f"absence scan: {len(phrases)} phrases + {len(WITHHELD_ID_PREFIXES)} id prefixes; {len(scanned)} files raw, "
          f"{d['files']} Parquet files decoded ({d['values']} values); no hit")

    # size
    total, n = 0, 0
    for root, _, files in os.walk(out):
        for f in files:
            total += os.path.getsize(os.path.join(root, f)); n += 1
    site["size"] = {"files": n + 0, "bytes": total}
    dump("site.json", site)
    print(f"site: {out}\n  {n} files, {total} bytes ({total / 1048576:.1f} MiB); strings {len(player_strings)} + {len(keeper_strings)} withheld; "
          f"{len(questions)} questions; {sum(len(r['items']) for r in runs)} samples; {len(ui)} interface strings")


main()

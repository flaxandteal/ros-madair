#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Apply sample-review-export.json (written by verify.mjs through the page's own
export button) to a COPY of the sources and check every kind of id lands.

    test_apply_review.py <english world input>      # rm-bench-data/blind-rerun/world/input
"""
import json, os, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = sys.argv[1]
tmp = tempfile.mkdtemp(prefix="apply-review-")
irish, page, out = os.path.join(tmp, "irish"), os.path.join(tmp, "page"), os.path.join(tmp, "world")
os.makedirs(irish); os.makedirs(page)
for f in ("make_world.py", "game-ga.tmpl", "game-ga-nodump.tmpl"):
    shutil.copy(os.path.join(HERE, "..", f), irish)
shutil.copy(os.path.join(HERE, "page", "ui-strings.json"), page)
export = os.path.join(HERE, "sample-review-export.json")


def apply(path, *extra):
    return subprocess.run([sys.executable, os.path.join(HERE, "apply_review.py"), path, "--irish", irish, "--page", page, *extra],
                          text=True, capture_output=True)


def check(what, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + what + (f": {detail}" if detail and not ok else ""))
    check.failed += not ok
check.failed = 0

dry = apply(export, "--dry-run")
check("dry run writes nothing", dry.returncode == 0 and not os.path.exists(os.path.join(irish, "corrections.json")), dry.stdout + dry.stderr)
r = apply(export, "--src", SRC, "--out", out)
check("applies cleanly", r.returncode == 0 and "corrections applied: 5" in r.stdout, r.stdout + r.stderr)
check("names the strings that still hold a changed name", "'Túr Chaeil' (from record/place/03/name) in record/person/04/description" in r.stdout and "in question/M2" in r.stdout, r.stdout)
read = lambda *p: open(os.path.join(*p), encoding="utf-8").read()
vocab = read(out, "input", "vocabularies", "vocab.json")
check("vocabulary term corrected in the world", "Fear farantóireachta" in vocab and '"value": "Farantóir"' not in vocab)
place = json.loads(read(out, "input", "resources", "place", "r.json"))["business_data"]["resources"][2]
check("record name corrected (descriptor and label tile)", place["resourceinstance"]["name"] == "Túr Caeil"
      and place["tiles"][0]["data"]["b2000000-0000-4000-8000-00000000000b"]["ga"]["value"] == "Túr Caeil")
check("field text corrected", "scuabtar ar shiúl leis an tsruth é" in read(out, "input", "resources", "rule", "r.json"))
check("ground truth follows", json.loads(read(out, "ground_truth.json"))["names"]["62000000-0000-4000-8000-000000000003"] == "Túr Caeil")
md = read(out, "REVIEW-strings.md")
check("review table marks what was reviewed", "| Place | Áit | reviewed (ok) |" in md and "| Ferryman | Fear farantóireachta | reviewed (change): rare word; this is what we say |" in md)
for f in ("game-ga.tmpl", "game-ga-nodump.tmpl"):
    t = read(irish, f)
    check(f"question rewritten in {f}", "C10. Cad iad na túir atá ann, agus cé acu atá ina fhothrach?" in t and "C10. Cé na túir" not in t and "C11. Cá huair" in t)
ui = json.loads(read(page, "ui-strings.json"))
check("interface string corrected", ui["nav.browse"]["ga"] == "Amharc thart" and ui["nav.browse"]["reviewed"]["status"] == "change")
corr = json.loads(read(irish, "corrections.json"))
check("a sample's mark is kept", corr["samples"]["sample/on-h/C12"]["note"].startswith("'gur bhí'"))
check("corrections keep the table's draft as `was`", corr["strings"]["concept/Ferryman"] == {**corr["strings"]["concept/Ferryman"], "ga": "Fear farantóireachta", "was": "Farantóir"})
again = apply(export, "--src", SRC, "--out", out)
check("applying the same export again changes nothing", again.returncode == 0 and "corrections applied: 0" in again.stdout, again.stdout + again.stderr)
bi = subprocess.run([sys.executable, os.path.join(irish, "make_world.py"), SRC, os.path.join(tmp, "bi"), "--bilingual"], text=True, capture_output=True)
check("the bilingual world takes the corrections too", bi.returncode == 0 and "5 corrections applied" not in bi.stderr and "Fear farantóireachta" in read(tmp, "bi", "input", "vocabularies", "vocab.json")
      and '"value": "Ferryman"' in read(tmp, "bi", "input", "vocabularies", "vocab.json"), bi.stdout + bi.stderr)
stale = json.load(open(export, encoding="utf-8"))
stale["items"] = {"concept/Smith": {"status": "change", "ga": "Gabha geal", "was": "Gobha", "note": ""}, "nope/x": {"status": "ok"}}
sp = os.path.join(tmp, "stale.json"); json.dump(stale, open(sp, "w"))
s = apply(sp)
check("a stale correction and an unknown id are refused", s.returncode == 1 and "STALE, not applied: concept/Smith" in s.stdout and "UNKNOWN id, not applied: nope/x" in s.stdout
      and "concept/Smith" not in json.loads(read(irish, "corrections.json"))["strings"], s.stdout + s.stderr)
shutil.rmtree(tmp)
print(f"{'FAILED' if check.failed else 'all passed'}")
sys.exit(1 if check.failed else 0)

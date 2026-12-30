#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# © Flax & Teal Limited. Aonach Mór Responder — the THREE SIGNED SLICES.
#
# Produces the signed heads the Responder/insurer app composes, proving the
# default-deny tier (egress-by-emit) AND the "two independent owners compose
# on-device" beat on real-shaped Aonach data. Each slice is a separately-signed
# head; the demo composes the two the responder needs, and gives the insurer only
# its own.
#
#   building_head/  — OWNER 1 (council). All buildings with capacity / service-role /
#                     insured_value / footprint (+ their sites). NO persons.
#   contact_head/   — OWNER 2 (a contacts custodian). The keyholders (persons), whose
#                     keyholder_for links point at building_head's building ids — a
#                     SHARED-ID join composed on-device, NOT a merged dump.
#   insurer_head/   — the TIERED window: ONLY the covered buildings (insured_value +
#                     capacity + footprint). Persons/orgs PHYSICALLY ABSENT; it is a
#                     different artifact, not a filtered view. manifest.tier declares
#                     the scope; the signed snapshot_id covers it.
#
# Responder app opens  building_head + contact_head  → tap a building → its
# keyholders via cited_by ACROSS the two signed slices.
# Insurer window opens  insurer_head  alone → covered buildings + ΣTIV, no contacts.
#
# The protection is L0 (absence) + distribution control: each party is handed a
# genuinely scoped artifact. (L1 — a typed "denied" at compile time — is the honest
# UX on top; see crates/ros-madair-duck/tests/tier.rs.)
#
# Usage:
#   cargo build -p ros-madair-emit --bin ros-madair-emit
#   example/aonach_mor/build/responder_slices.sh [COUNT] [OUT_DIR] [REPLICAS]
#
# Environment, all optional:
#   EMIT                      the emitter binary (default: this repo's debug build)
#   KEY                       the signing key file; created if absent. The default is inside
#                             OUT_DIR, which is emptied first, so every run then signs with a
#                             new key. Give a path outside OUT_DIR to keep one signer.
#   AFTER_GENERATE            a shell command run once the world is generated and before any
#                             head is emitted, with the data directory as "$1": the place to
#                             swap real geometry or names into the generated records (ids kept).
#   BUILDING_OWNER            the building head's owner name
#   ROS_MADAIR_RENDER_FIELDS  the fields promoted onto the grid edge
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
COUNT="${1:-200}"
OUT="${2:-$REPO/target/aonach-slices}"
# REPLICAS re-samples each footprint N times (dispersed into the urban fabric) to scale the
# building stock beyond the ~33k real footprints — deterministic, so the buildings match the
# published docs corpus. e.g. 33172 × 2 ≈ 66k. The relational world (orgs/persons/insurance)
# scales proportionally off the same stream.
REPLICAS="${3:-1}"
EMIT="${EMIT:-$REPO/target/debug/ros-madair-emit}"
BASE="https://rosmadair.example.org/aonach_mor/"
SEED="${SEED:-1904}"

[ -x "$EMIT" ] || { echo "build the emitter first: cargo build -p ros-madair-emit --bin ros-madair-emit"; exit 1; }

DATA="$OUT/data"
rm -rf "$OUT"; mkdir -p "$DATA"

# Promote the responder's card/pin fields onto the grid edge (RM render_fields config — the
# DOMAIN names them; RM reads the list). The building graph carries these; other graphs skip them.
export ROS_MADAIR_RENDER_FIELDS="${ROS_MADAIR_RENDER_FIELDS:-service_roles,capacity,height_m,cluster_type}"

echo "== 1. generate the coherent world (buildings → keyholders → orgs → coverage) =="
python3 "$HERE/emit_buildings.py"      --count           "$COUNT" --replicas "$REPLICAS" --out "$DATA" >/dev/null
python3 "$HERE/emit_organisations.py"  --footprints-count "$COUNT" --replicas "$REPLICAS" --seed "$SEED" --out "$DATA" >/dev/null
python3 "$HERE/emit_persons.py"        --footprints-count "$COUNT" --replicas "$REPLICAS" --seed "$SEED" --out "$DATA" >/dev/null
python3 "$HERE/emit_insurance.py"      --footprints-count "$COUNT" --replicas "$REPLICAS" --seed "$SEED" --out "$DATA" >/dev/null
if [ -n "${AFTER_GENERATE:-}" ]; then
  echo "== 1b. AFTER_GENERATE =="
  bash -c "$AFTER_GENERATE" after-generate "$DATA"
fi

echo "== 2. covered-building ids + the model graph ids =="
python3 - "$DATA" <<'PY'
import json, sys, glob
data = sys.argv[1]
def resources(model):
    out = []
    for f in glob.glob(f"{data}/resources/{model}/*.json"):
        out += json.load(open(f)).get("business_data", {}).get("resources", [])
    return out
rid = lambda r: r["resourceinstance"]["resourceinstanceid"]
buildings = {rid(r) for r in resources("building")}
refs = set()
def walk(o):
    if isinstance(o, dict):
        if isinstance(o.get("resourceId"), str): refs.add(o["resourceId"])
        for v in o.values(): walk(v)
    elif isinstance(o, list):
        for v in o: walk(v)
for r in resources("insurance_coverage"): walk(r)
covered = sorted(refs & buildings)
open(f"{data}/covered_ids.txt", "w").write("\n".join(covered) + "\n")
gid = {}
for f in glob.glob(f"{data}/graphs/*.json"):
    g = json.load(open(f))["graph"][0]
    gid[g["name"]] = g["graphid"]
# building site person organisation policy coverage
order = ["Building", "Site", "Person", "Organisation", "Insurance policy", "Insurance coverage"]
open(f"{data}/.gids", "w").write("\n".join(gid[k] for k in order) + "\n")
print(f"   {len(buildings)} buildings, {len(covered)} covered")
PY
mapfile -t G < "$DATA/.gids"
BUILDING="${G[0]}"; SITE="${G[1]}"; PERSON="${G[2]}"; ORG="${G[3]}"; POLICY="${G[4]}"; COVERAGE="${G[5]}"

echo "== 2b. split-layers: redact the keyholder OPEN layer (existence, no values) =="
# The split-layers OPEN keyholder layer carries the keyholder_for LINK (so the app
# can COUNT keyholders per building via cited_by — "2 keyholders recorded") but NOT
# the name/phone VALUES or the name-bearing descriptor. The CLOSED layer (step 4b)
# carries those, grant-gated. §8.1: the count comes from the open layer's link
# structure, never from the closed values. Same person ids in both, so cited_by
# (open) and descriptors (closed) line up after an opening.
DATA_OPEN="$OUT/data_open"
rm -rf "$DATA_OPEN"; mkdir -p "$DATA_OPEN/graphs" "$DATA_OPEN/resources/person"
python3 - "$DATA" "$DATA_OPEN" "$PERSON" <<'PY'
import json, sys, glob, uuid, os
data, data_open, person_gid = sys.argv[1], sys.argv[2], sys.argv[3]
# Keep ONLY the keyholder_for nodegroup; drop name/contact/notes/role/etc.
KEEP = {str(uuid.uuid5(uuid.UUID(person_gid), "keyholder_for"))}
# Copy the person graph verbatim (schema is open — the open layer IS the catalogue).
for g in glob.glob(f"{data}/graphs/*.json"):
    doc = json.load(open(g))
    if doc["graph"][0]["graphid"] == person_gid:
        json.dump(doc, open(f"{data_open}/graphs/{os.path.basename(g)}", "w"))
kept_people = kept_links = 0
for f in glob.glob(f"{data}/resources/person/*.json"):
    bundle = json.load(open(f))
    out = []
    for r in bundle.get("business_data", {}).get("resources", []):
        tiles = [t for t in r.get("tiles", []) if t.get("nodegroup_id") in KEEP]
        if not tiles:
            continue  # a person who keyholds nothing contributes no existence here
        ri = r["resourceinstance"]
        # Neutral descriptor — the name lives ONLY in the closed layer.
        ri["descriptors"] = {"en": {"name": "Keyholder", "description": "", "map_popup": ""}}
        out.append({"resourceinstance": ri, "tiles": tiles})
        kept_people += 1
        kept_links += sum(len(t["data"].get(next(iter(KEEP)), [])) for t in tiles)
    if out:
        json.dump({"business_data": {"resources": out}},
                  open(f"{data_open}/resources/person/{os.path.basename(f)}", "w"))
print(f"   open keyholder layer: {kept_people} keyholders, {kept_links} building links (no names)")
PY

echo "== 2c. split-layers: the WELFARE help-register pair (vulnerable persons, FRICTION) =="
# A SECOND closed layer, owned by Social Welfare Dept — the vulnerable-person case the
# designer gates behind board 07 (reason + press-and-hold). Same open/closed split as
# keyholders: open = the keyholder_for LINK only (the per-building COUNT, no names);
# closed = the names, FRICTION-gated. A DISTINCT subset of persons re-cast with new ids
# (uuid5 "welfare:"+id) so a welfare registrant is not the same resource as a keyholder.
DATA_WELFARE="$OUT/data_welfare"; DATA_WELFARE_OPEN="$OUT/data_welfare_open"
rm -rf "$DATA_WELFARE" "$DATA_WELFARE_OPEN"
mkdir -p "$DATA_WELFARE/graphs" "$DATA_WELFARE/resources/person" "$DATA_WELFARE_OPEN/graphs" "$DATA_WELFARE_OPEN/resources/person"
python3 - "$DATA" "$DATA_WELFARE" "$DATA_WELFARE_OPEN" "$PERSON" <<'PY'
import json, sys, glob, uuid, os
data, wc, wo, pg = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
KH = str(uuid.uuid5(uuid.UUID(pg), "keyholder_for"))
# copy the person graph into both heads
for g in glob.glob(f"{data}/graphs/*.json"):
    doc = json.load(open(g))
    if doc["graph"][0]["graphid"] == pg:
        json.dump(doc, open(f"{wc}/graphs/{os.path.basename(g)}", "w"))
        json.dump(doc, open(f"{wo}/graphs/{os.path.basename(g)}", "w"))
closed, openr = [], []
n = people = 0
for f in glob.glob(f"{data}/resources/person/*.json"):
    for r in json.load(open(f)).get("business_data", {}).get("resources", []):
        tiles = [t for t in r.get("tiles", []) if t.get("nodegroup_id") == KH]
        if not tiles:
            continue
        n += 1
        if n % 4:  # ~1 in 4 persons is a welfare registrant (a plausible subset)
            continue
        ri = r["resourceinstance"]
        old = ri["resourceinstanceid"]
        new = str(uuid.uuid5(uuid.UUID(pg), "welfare:" + old))
        name = ((ri.get("descriptors") or {}).get("en") or {}).get("name") or "Resident"
        def recast(d, keep_name):
            ri2 = {**ri, "resourceinstanceid": new,
                   "descriptors": {"en": {"name": name if keep_name else "Resident needing help",
                                          "description": "Registered as needing assistance" if keep_name else "",
                                          "map_popup": ""}}}
            ts = [{**t, "resourceinstance_id": new} for t in tiles]
            d.append({"resourceinstance": ri2, "tiles": ts})
        recast(closed, True)   # names present — the CLOSED welfare layer
        recast(openr, False)   # link only, neutral descriptor — the OPEN welfare layer
        people += 1
json.dump({"business_data": {"resources": closed}}, open(f"{wc}/resources/person/welfare.json", "w"))
json.dump({"business_data": {"resources": openr}}, open(f"{wo}/resources/person/welfare.json", "w"))
print(f"   welfare help-register: {people} vulnerable registrants (open=link only, closed=names)")
PY

# Owner-declared provenance (presentation/policy, not crypto identity) — the field-register
# trust UI reads these beside the signature. Caller-provided as-of (fixed) keeps the manifest
# reproducible. Colours match the design review's per-owner swatches.
ASOF="${ASOF:-2026-10-22T00:00:00Z}"

echo "== 3. building_head (OWNER 1 — buildings + sites, no contacts) =="
"$EMIT" "$DATA" "$OUT/building_head" --base-uri "$BASE" \
  --tier council-buildings \
  --owner-name "${BUILDING_OWNER:-City Council · Asset Register}" --owner-colour "#2F7F7A" \
  --as-of "$ASOF" --freshness-window-secs 2592000 \
  --exclude-model "$PERSON" --exclude-model "$ORG" \
  --exclude-model "$POLICY" --exclude-model "$COVERAGE" >/dev/null

echo "== 4. contact_head (OWNER 2 — keyholders/persons, the CLOSED layer: names+numbers) =="
# The sensitive VALUES. layer=closed, needs_signal (stays with its owner, fetched on
# opening), role-granted to the ward officer, 30-min window. Grant/window/reasons all
# ride in the signed manifest — the unlock sheet generates every string from them.
"$EMIT" "$DATA" "$OUT/contact_head" --base-uri "$BASE" \
  --tier keyholder-contacts \
  --owner-name "Relief Network · Keyholders" --owner-colour "#A54C86" \
  --as-of "$ASOF" --freshness-window-secs 1209600 \
  --layer-role closed --layer-owner relief-network --layer-model keyholders \
  --closed-existence existence --closed-distribution needs_signal --closed-window-secs 1800 \
  --closed-grant field-officer-ward-4 \
  --closed-approver "their duty officer" \
  --closed-reason "active rescue" --closed-reason "welfare check" \
  --closed-reason "evacuation of this building" \
  --exclude-model "$BUILDING" --exclude-model "$SITE" \
  --exclude-model "$ORG" --exclude-model "$POLICY" --exclude-model "$COVERAGE" >/dev/null

echo "== 4b. contact_open_head (OWNER 2 — the OPEN layer: keyholder COUNTS, no names) =="
# Always on the device — the catalogue. Carries the keyholder_for link so the app
# counts "N keyholders recorded" per building; names/numbers are absent (step 2b).
"$EMIT" "$DATA_OPEN" "$OUT/contact_open_head" --base-uri "$BASE" \
  --owner-name "Relief Network · Keyholders" --owner-colour "#A54C86" \
  --as-of "$ASOF" --freshness-window-secs 1209600 \
  --layer-role open --layer-owner relief-network --layer-model keyholders >/dev/null

echo "== 4c. welfare pair (OWNER — Social Welfare Dept — the help register, FRICTION) =="
# The CLOSED help register: names of vulnerable persons. FRICTION-gated (board 07) —
# a granted role still has to choose a purpose and press-and-hold. on_phone so it opens
# straight away in a rescue. The OPEN head carries the link only (the per-building count).
"$EMIT" "$DATA_WELFARE" "$OUT/welfare_head" --base-uri "$BASE" \
  --owner-name "Social Welfare Dept · Help register" --owner-colour "#8A5A2B" \
  --as-of "$ASOF" --freshness-window-secs 1209600 \
  --layer-role closed --layer-owner social-welfare --layer-model help-register \
  --closed-existence existence --closed-distribution on_phone --closed-window-secs 1800 \
  --closed-grant field-officer-ward-4 \
  --closed-friction-reason --closed-friction-hold \
  --closed-approver "their duty officer" \
  --closed-reason "Rescue under way in this area" --closed-reason "Evacuating this building" \
  --closed-reason "Welfare check at an address" >/dev/null
"$EMIT" "$DATA_WELFARE_OPEN" "$OUT/welfare_open_head" --base-uri "$BASE" \
  --owner-name "Social Welfare Dept · Help register" --owner-colour "#8A5A2B" \
  --as-of "$ASOF" --freshness-window-secs 1209600 \
  --layer-role open --layer-owner social-welfare --layer-model help-register >/dev/null

echo "== 5. insurer_head (TIERED window — covered buildings only, no contacts) =="
"$EMIT" "$DATA" "$OUT/insurer_head" --base-uri "$BASE" \
  --tier insurer-book --include-resources "$DATA/covered_ids.txt" \
  --owner-name "Covered Book · Insurer" --owner-colour "#6E7F2E" \
  --as-of "$ASOF" --freshness-window-secs 2592000 \
  --exclude-model "$PERSON" --exclude-model "$ORG" >/dev/null

echo "== 6. each model's graph INTO its head, cut for the head's tier, BEFORE signing =="
# The hydrate/buffer path reads graph.json + graph_<gid>.json from the head dir; emit
# ships only parquet + manifest. Two rules:
#  * a TIERED head gets the graph `ros-madair-emit tier-graph` cuts with the head's own
#    exclusions (read back from its manifest.tier) — never the source graph, which names
#    every excluded field, card and collection, and the excluded models a kept link field
#    may point at. A model the tier excludes gets no graph at all.
#  * the graphs go in BEFORE `sign`: sign re-seals the manifest over every *.parquet and
#    *.json in the head, so the model files are listed and covered by the signature. Copied
#    in afterwards (as this script used to) they were unlisted and could be swapped unseen.
for head in building_head contact_open_head contact_head welfare_open_head welfare_head insurer_head; do
  python3 - "$OUT/$head" "$DATA/graphs" "$EMIT" <<'PY'
import json, sys, shutil, os, subprocess
hd, graphs, emit = sys.argv[1], sys.argv[2], sys.argv[3]
manifest = json.load(open(f"{hd}/manifest.json"))
tier = manifest.get("tier") or {}
cut = []
for ng in tier.get("exclude_nodegroups", []):
    cut += ["--exclude-nodegroup", ng]
for gid in tier.get("exclude_models", []):
    cut += ["--exclude-model", gid]
models = manifest.get("models", [])
written = 0
primary = None
for mod in models:
    src = f"{graphs}/{mod['graph_id']}.json"
    dst = f"{hd}/graph_{mod['graph_id']}.json"
    if not os.path.exists(src):
        print(f"   MISSING graph {mod['graph_id']} ({mod['slug']})"); continue
    if cut:
        r = subprocess.run([emit, "tier-graph", src, dst, *cut], capture_output=True, text=True)
        if r.returncode != 0:
            sys.exit(f"tier-graph {src}: {r.stderr.strip()}")
        if r.stdout.strip() != "written":
            continue  # the tier excludes this model: no graph
    else:
        shutil.copy(src, dst)
    written += 1
    if primary is None:
        primary = dst
if primary:
    shutil.copy(primary, f"{hd}/graph.json")  # primary = the spine (grid-carrying) model
print(f"   {os.path.basename(hd)}: {written} graph(s) {'cut for tier ' + tier['name'] if cut else 'copied'}")
PY
done

echo "== 7. sign + verify all three (one owner key each would be ideal; one key here) =="
KEY="${KEY:-$OUT/aonach_signing.key}"
for head in building_head contact_open_head contact_head welfare_open_head welfare_head insurer_head; do
  "$EMIT" sign "$OUT/$head" "$KEY" --actor https://flaxandteal.co.uk --actor-name "Flax & Teal" --role endorsed >/dev/null
  printf "   %-15s " "$head:"; "$EMIT" verify "$OUT/$head"
done

echo "== done =="
echo "   RESPONDER default:   $OUT/building_head  +  $OUT/contact_open_head  (counts, locked)"
echo "   ON OPENING adds:     $OUT/contact_head   (layer=closed, needs_signal, 30-min grant)"
echo "   INSURER opens:       $OUT/insurer_head   (tier insurer-book — contact-free, signed)"

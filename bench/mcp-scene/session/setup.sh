#!/usr/bin/env bash
# Emit the Hollowmere heads for the Cairn session test: the full (keeper) head and the PLAYER
# tier the players run on, both with a text index on every string and term vectors, both signed
# with a throwaway key. Nothing here writes to the repo or to cairn-world.
#   usage: setup.sh            (from anywhere; paths are absolute)
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../../.." && pwd)"
DATA="${RM_BENCH_DATA:-$REPO/../rm-bench-data}"
OUT="$DATA/cairn-session"
SRC="$DATA/blind-rerun/cairn/input"          # cairn-world's ashes-of-hollowmere view, copied earlier
MODEL="$DATA/term-vectors/model/bge-small-en-v1.5"
EMIT="$REPO/target/release/ros-madair-emit"

mkdir -p "$OUT/keys" "$OUT/heads" "$OUT/graphs-player"
[ -d "$OUT/input" ] || cp -rf "$SRC" "$OUT/input"

# ---- what the keeper keeps (DESIGNATED: the view has no keeper/player split of its own) ----
# 1. the relic "Rusted Gibbet Key" (whole record: its existence is the secret; revealed in scene 4)
SECRET_RECORD=f83140e4-9410-59ad-9a3c-28778dff893d
# 2. an NPC's numbers and stat block (hp, str, dex, wil, armor, statblock): never revealed
NPC_STATS="1e3c6cb5-1b09-5705-b940-267b88443c38 a9bffc99-fabc-5b72-8a0a-b2891ac6cb35 6e3d7855-2c1b-53a7-95ed-88203419de06 ded7ebe9-8f45-501d-ba4c-9dda3addaf02 c631cb07-f94c-5e4a-90cc-d40ca73141c1 f45c5e3f-2189-55b4-81a2-e486540ce8b0"
# 3. a group's disposition towards the party: never revealed
GROUP_DISPOSITION=4510d497-028a-5220-8e1a-0bde2bd4fa25
EX=(); for ng in $NPC_STATS $GROUP_DISPOSITION; do EX+=(--exclude-nodegroup "$ng"); done

python3 - "$OUT/input" "$SECRET_RECORD" > "$OUT/player-ids.txt" <<'PY'
import json, glob, sys
for f in sorted(glob.glob(sys.argv[1] + "/resources/*.json")):
    for r in json.load(open(f))["business_data"]["resources"]:
        i = r["resourceinstance"]["resourceinstanceid"]
        if i != sys.argv[2]:
            print(i)
PY

df -h "$OUT" | tail -1
rm -rf "$OUT/heads/full" "$OUT/heads/player"
"$EMIT" "$OUT/input" "$OUT/heads/full" --text-all-strings --vectors-model "$MODEL" > "$OUT/emit-full.log" 2>&1
"$EMIT" "$OUT/input" "$OUT/heads/player" --text-all-strings --vectors-model "$MODEL" \
    --tier player "${EX[@]}" --include-resources "$OUT/player-ids.txt" > "$OUT/emit-player.log" 2>&1
for g in "$OUT"/input/graphs/*.json; do
    "$EMIT" tier-graph "$g" "$OUT/graphs-player/$(basename "$g")" "${EX[@]}" > /dev/null
done
"$EMIT" sign "$OUT/heads/full" "$OUT/keys/publisher.key" > /dev/null
"$EMIT" sign "$OUT/heads/player" "$OUT/keys/publisher.key" > /dev/null
"$EMIT" pubkey "$OUT/keys/publisher.key" > "$OUT/keys/publisher.pub"
for p in wren corvin isolde; do "$EMIT" pubkey "$OUT/keys/$p.key" > "$OUT/keys/$p.pub"; done
"$EMIT" verify "$OUT/heads/full"; "$EMIT" verify "$OUT/heads/player"
grep -o '"format_version":[0-9]*\|"version":[0-9]*' "$OUT/heads/player/manifest.json" | head -2
du -sh "$OUT/heads/full" "$OUT/heads/player"

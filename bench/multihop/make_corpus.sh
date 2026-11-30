#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build one multihop benchmark corpus end to end (bench/multihop/SPEC.md):
#   gen_hop_corpus -> ros-madair-emit -> sign (throwaway key) -> verify -> READY
#
#   bench/multihop/make_corpus.sh --edges N --out DIR [--seed 42]
#   bench/multihop/make_corpus.sh --ready-only --out DIR   # existing corpus: verify + READY only
#
# READY is written ONLY after every step exits 0, and contains the corpus fingerprint
# sha256(stats.json || seeds.json) — a consumer polling READY never sees a partial head.
# The generator itself writes GEN_DONE, not READY.
#
# Binaries: target/release/examples/gen_hop_corpus and target/release/ros-madair-emit. If one
# is missing it is built with explicit targets and -j2 (never a bare cargo build).
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
GEN="$REPO/target/release/examples/gen_hop_corpus"
EMIT="$REPO/target/release/ros-madair-emit"
MIN_FREE_GB=15

EDGES="" OUT="" SEED=42 READY_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --edges) EDGES="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --seed) SEED="$2"; shift 2 ;;
    --ready-only) READY_ONLY=1; shift ;;
    *) echo "unknown arg $1" >&2; exit 2 ;;
  esac
done
[ -n "$OUT" ] || { echo "usage: $0 --edges N --out DIR [--seed S] | --ready-only --out DIR" >&2; exit 2; }
[ "$READY_ONLY" = 1 ] || [ -n "$EDGES" ] || { echo "--edges is required" >&2; exit 2; }

fingerprint() { cat "$1/stats.json" "$1/seeds.json" | sha256sum | cut -d' ' -f1; }

ensure_bins() {
  if [ ! -x "$EMIT" ]; then
    (cd "$REPO" && cargo build --release -j2 -p ros-madair-emit --bin ros-madair-emit)
  fi
  if [ "$READY_ONLY" = 0 ] && [ ! -x "$GEN" ]; then
    (cd "$REPO" && cargo build --release -j2 -p ros-madair-emit --example gen_hop_corpus)
  fi
}

ensure_bins
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
rm -f "$OUT/READY"

if [ "$READY_ONLY" = 0 ]; then
  free_gb=$(df -BG --output=avail "$OUT" | tail -1 | tr -dc '0-9')
  if [ "$free_gb" -lt "$MIN_FREE_GB" ]; then
    echo "only ${free_gb} GB free under $OUT (< ${MIN_FREE_GB} GB): refusing" >&2; exit 1
  fi
  echo "== gen ($EDGES edges, seed $SEED) -> $OUT"
  rm -rf "$OUT/input" "$OUT/csv" "$OUT/head"
  /usr/bin/time -v "$GEN" --edges "$EDGES" --out "$OUT" --seed "$SEED" 2> "$OUT/gen.time"
  [ -f "$OUT/GEN_DONE" ] || { echo "generator did not write GEN_DONE" >&2; exit 1; }

  echo "== emit -> $OUT/head"
  /usr/bin/time -v "$EMIT" "$OUT/input" "$OUT/head" --memory-limit 12GB --no-render-cache \
    > "$OUT/emit.out" 2> "$OUT/emit.log"
  grep -E "Elapsed|Maximum resident" "$OUT/emit.log" || true

  echo "== sign (throwaway key)"
  KEYDIR="$(mktemp -d)"
  trap 'rm -rf "$KEYDIR"' EXIT
  "$EMIT" sign "$OUT/head" "$KEYDIR/throwaway.key"
fi

echo "== verify"
[ -f "$OUT/GEN_DONE" ] || [ "$READY_ONLY" = 1 ] || { echo "no GEN_DONE" >&2; exit 1; }
for f in stats.json seeds.json params.json head/manifest.json; do
  [ -s "$OUT/$f" ] || { echo "missing $OUT/$f" >&2; exit 1; }
done
"$EMIT" verify "$OUT/head"   # exits non-zero unless 'verified'

fp="$(fingerprint "$OUT")"
printf '%s\n' "$fp" > "$OUT/READY.tmp"
mv -f "$OUT/READY.tmp" "$OUT/READY"
echo "READY $fp"

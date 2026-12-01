#!/bin/bash
# Measure the vector channel of term resolution on the spike's queries.
#
#   bench/terms/vectors_eval.sh <model dir> <head with terms_vectors.parquet> [work dir]
#
# <model dir>: model.onnx, tokenizer.json, rm-embed.json (crates/ros-madair-embed).
# <head>:      a head emitted with vectors from that model, e.g. the AAT head:
#                ros-madair-emit vectors <copy of labels-aat/head> --model <model dir> --data <labels-aat/input>
# Writes bench/terms/results/vectors.md. Nothing is downloaded.
#
# The last section ("Saying nothing close") measures the similarity floor: the
# one compiled in for the model (`Floor::for_model`), or FLOOR=<label>,<note>.
# To choose a floor for a model that has none:
#   vector_eval grid <work dir>/vectors.tsv > grid.tsv && python3 bench/terms/floor.py grid.tsv
# OUT=<file> writes somewhere other than results/vectors.md (another model's run).
set -euo pipefail
MODEL=$1; HEAD=$2; WORK=${3:-$(mktemp -d)}
REPO=$(cd "$(dirname "$0")/../.." && pwd)
cd "$REPO"
mkdir -p "$WORK"
cargo run --release -j2 -p ros-madair-resolve --example vector_eval -- texts "$WORK/texts.tsv"
cargo run --release -j2 -p ros-madair-mcp --features vectors --example term_vectors_dump -- \
    "$MODEL" "$WORK/texts.tsv" "$WORK/vectors.tsv" --head "$HEAD"
OUT=${OUT:-bench/terms/results/vectors.md}
cargo run --release -j2 -p ros-madair-resolve --example vector_eval -- run "$WORK/vectors.tsv" \
    ${FLOOR:+--floor "$FLOOR"} > "$OUT"
echo "wrote $OUT (work files in $WORK)"

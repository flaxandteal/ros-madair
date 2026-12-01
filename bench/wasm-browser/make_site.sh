#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Lay out the directory the harness serves (symlinks only; nothing is copied):
#
#   <site>/heads/<layer>/     the heads under test
#   <site>/graphs/<dataset>/  their models (the emit inputs' graphs/)
#   <site>/pkg/               the wasm package (wasm-pack's out-dir)
#
#   make_site.sh <site> <bench-data> <mixed-dir>
#
# <bench-data> holds text-1M/zipf-head (+ zipf-input) and labels-aat/{head,input,
# overlay-synonyms}; <mixed-dir> holds the heads emitted from gen_mixed.py's
# inputs (mixed-base, mixed-overlay, mixed-overlay-contrib, mixed-overlay-notext,
# mixed-overlay-notes) and mixed-input/.
set -euo pipefail
site=$1; data=$2; mixed=$3
repo=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$site/heads" "$site/graphs"
link() { ln -sfn "$1" "$2"; }
link "$data/text-1M/zipf-head"              "$site/heads/zipf"
link "$data/text-1M/zipf-input/graphs"      "$site/graphs/zipf"
link "$data/labels-aat/head"                "$site/heads/aat"
link "$data/labels-aat/overlay-synonyms"    "$site/heads/aat-synonyms"
link "$data/labels-aat/input/graphs"        "$site/graphs/aat"
for h in mixed-base mixed-overlay mixed-overlay-contrib mixed-overlay-notext mixed-overlay-notes; do link "$mixed/$h" "$site/heads/$h"; done
link "$mixed/mixed-input/base/graphs"       "$site/graphs/mixed"
link "$repo/crates/ros-madair-wasm/pkg"     "$site/pkg"
echo "site laid out at $site"

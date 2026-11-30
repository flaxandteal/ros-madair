# Facet timings

Output of `crates/ros-madair-duck/examples/facet_bench.rs` on the multihop corpora
(`<bench-data>/{1M,10M}`), i7-1370P, 20 warm runs per figure. `count` is
`count_records_linked` of the query, `facet` is `facet_counts_linked` of the same query with
the facet(s). File name = `<scale>[-overlay-<variant>]-t<threads>.txt`.

| File | What |
|---|---|
| `1M-t8`, `1M-t4`, `10M-t8`, `10M-t4` | one layer (the head as is) |
| `1M-overlay-before-*` | head + a 1000-Building overlay, layer composition as it was (derived stores shadowed on their own keys, `NOT EXISTS`). Two runs each. Its counts are the WRONG ones: the overlay clears keyholders, and they are still counted |
| `1M-overlay-notexists-*` | the fix in its first form: tile keys added to the `NOT EXISTS`. Correct, slower. Two runs each |
| `1M-overlay-after-*` | the fix as committed: tile keys, left anti-join. Correct, faster than before. Two runs each |

The overlay was written by `facet_bench <corpus> --make-overlay <dir>`: every 76th Building's
profile tile re-emitted with role `Depot` and an empty keyholder list. `before`, `notexists` and
`after` runs were interleaved. See `docs/design/facets.md`.

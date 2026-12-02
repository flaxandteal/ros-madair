# One head, two languages: what alizarin and Rós Madair really carry

2026-12-01. Written while building the bilingual (English + Irish) review site for the scene
fixture world (`bench/mcp-scene/irish/site/`). alizarin is pinned at `=2.0.0-alpha.153` (Rust
crates and the npm package of the same version); the head format is 8 and is not changed by
anything here.

**The Irish used to test this is an unverified machine draft.** Nothing below is a claim about
the Irish; it is about where a second language can and cannot live.

Evidence is marked **run** (an experiment in this pass: the emitter, the MCP server, the wasm
package or the alizarin npm package was run and the output read) or **read** (the code was read,
not run). Paths: `AZ` = `alizarin-core-2.0.0-alpha.153/`, `XA` =
`alizarin-extension-api-2.0.0-alpha.153/` in the cargo registry.

## Short version

A head holds two languages in exactly three stores, and selects between them almost nowhere:

- **tile strings** (`tiles_*.data`): every language of every localised string, verbatim;
- **`concept_labels.parquet`**: one row per (collection, concept, `lang`, kind, text);
- **the text index**: every language's words, merged, with no record of which language a word is in.

Everything else is ONE string chosen when the head was written, by the rule "English, else the
lowest language tag": a record's display name and description, link titles, the catalogue's
concept label (so hydrated concept values and facet labels), the model name's slug. Node names
are one plain string in alizarin itself.

Before this pass a single language argument reached: `hydrate(languages)` for tile strings
(native, Python, MCP `--lang`), and the MCP server's vocabulary (`browse`, `find`). It did not
reach the browser at all (the wasm package had no language argument), nor hydrated concept
values, nor facets, nor model names, which on a graph named in two languages came out in a
**different language from one server start to the next** (run: six starts of
`ros-madair-mcp --lang ga` on the bilingual head gave `Person`/`Duine`, `Place`/`Áit` in six
different mixtures, and the slugs changed with them).

## What was changed (no on-disk change, no FORMAT_VERSION bump)

| change | where | test |
|---|---|---|
| `language_rank_sql`, `preferred_labels_select(languages)`: one preferred label per concept in the caller's languages (a tag answers for its subtags, then English, then the lowest tag), over the `concept_labels` view | `ros-madair-compile/src/concept_labels.rs` | unit |
| `FacetPlan::with_label_languages(languages)`: a compiled facet statement with its bucket labels from that select; counts, keys, order untouched; the catalogue's label is the fallback | `ros-madair-compile/src/facet.rs` | unit |
| `Compiler.setLanguages(languages, hasConceptLabels)`; `compileFacets` then labels in those languages; `Compiler.schemaLabels()` (model name from the graph `name`, field name from the widget label, field-group name from the card `name`, each with the language given and where it came from); `preferredLabelsSql(languages)` | `ros-madair-wasm/src/lib.rs` | unit; and executed in Chromium by `bench/mcp-scene/irish/site/verify.mjs` |
| `DuckReader::facet_counts_in_languages`, `DuckReader::concept_labels_in(languages)` | `ros-madair-duck/src/facet.rs`, `lib.rs` | executed: `tests/facets.rs` (`concept_bucket_labels_follow_the_callers_languages`, `the_hydration_label_map_follows_the_callers_languages`) |
| `graph_name_in(graph, languages)`: a model's name by rule, never by map order; used by `ModelCatalog` (English-first, as the manifest slug) | `ros-madair-query/src/lib.rs` | unit |
| MCP: model names follow `--lang` and are stable; the slug is always the manifest's (from the English-first name); a record's concept values are labelled in the session's languages, as `browse` already labelled them | `ros-madair-mcp/src/session.rs` | executed: `tests/bilingual.rs` |
| emit: the term-vector schema strings take the model name by the same rule | `ros-madair-emit/src/vectors.rs` | existing |

Not changed, because each needs a new column or a new file: a display name or description per
language; a language per text posting; a language-keyed catalogue label; anything about slugs.

## The table

"One `lang` flips it through": what the review site hands its `?lang=` argument to for that item.
**page** means neither library selects it by language and the page picks, and marks it so.

| thing | alizarin carries it per language? | RM emits it per language? | RM selects by language? | in the browser path | one `lang` flips it through |
|---|---|---|---|---|---|
| **String value of a tile** `{en:…, ga:…}` | yes (`AZ src/type_serialization/strings.rs`) | yes, verbatim in `tiles_*.data` (run) | native: `hydrate_tiles_with_labels(…, languages)` → one string per node, with fallback (`ros-madair-duck/src/hydrate.rs:44`); MCP `--lang`. Never both at once. | raw `data` by SQL; no hydration in the wasm package | **alizarin**: `forDisplayJson(cascade, lang)` over tiles the page reads by SQL (run: `Old Bran` / `Sean-Bhran`) |
| **Concept preferred label** | yes (`SkosConcept.pref_labels`, `RdmConcept`) | yes: `concept_labels.parquet`, `kind='pref'`, `lang` column (run). ALSO once, single, in `concept_catalog.label`: English, else lowest tag (`ros-madair-emit/src/parquet.rs:419`; run: `Innkeeper`) | MCP vocabulary by `--lang` (`session.rs` `load_vocab`). Hydrated concept VALUES read the catalogue label and ignored the language (run: `--lang ga` gave `"role": "Innkeeper"` beside `browse` → `Óstóir`): **fixed** (`concept_labels_in`) | `concept_labels` view; **new** `preferredLabelsSql` | record values: **alizarin** `WasmRdmCache.lookupLabel(collection, concept, lang)` (run; its fallback is English, then its first). Lists: **RM** `preferredLabelsSql([lang])` |
| **Alternative labels, scope notes** | yes per language; `RdmConcept.scope_note` holds ONE note per language (read) | yes, `kind='alt'` / `'note'` rows; first scope note per language only (read: `ros-madair-emit/src/labels.rs`) | MCP matches labels of every language without telling them apart (`resolve::Label` has no language; read) | the view's `lang` column | **page** (SQL `WHERE lang = …`); no library call selects them |
| **Hidden labels** | SKOS: yes; dropped by `skos_to_rdm_collection` (read) | no rows written from SKOS (`labels.rs` `hidden_labels_of`; read); an overlay's hand-built file can add them | matched, never shown | — | not shown |
| **Collection label** | `SkosCollection.pref_labels` per language; `RdmCollection.name` single, English (read) | yes, `kind='collection'` rows per language (run: `Roles` / `Róil`) | `DuckReader::collections()` English-first, fixed (`lib.rs:2256`, read); MCP by `--lang` | the view | **page** (SQL on the `lang` column) |
| **Model (graph) name** | yes: `StaticGraph.name` is a `StaticTranslatableString` (run: a `{en, ga}` map is accepted). No selector by language; `display_name()` returns whichever key a `HashMap` yielded first (`XA src/graph/translatable.rs`; run: nondeterministic) | one language: the manifest `slug` from the English-first name (`ros-madair-emit/src/input.rs` `graph_name`; run: `person` for `{en: Person, ga: Duine}`). No name is stored in the head | MCP: was `display_name()`, **fixed** to follow `--lang` | **new** `Compiler.schemaLabels()` | **RM** `setLanguages` → `schemaLabels` |
| **Field (node) name** | **no**: `StaticNode.name` is a `String` (run: a map is refused, `invalid type: map, expected a string`). The translatable places are the widget label (`cards_x_nodes_x_widgets[].label`) and the card `name` | not in the head (the graph JSON is served beside it); `tier-graph` keeps cards and widgets (run) | MCP shows `node.name`: one string | **new** `schemaLabels()` reads widget label, then card name, then `node.name` (which has no language) | **RM** `schemaLabels`. The fixture graphs have no cards, so `make_world.py --bilingual` writes a card per field group and a widget label per field as the carrier |
| **Field alias** | no (an identifier) | — | — | — | stays English; never translated |
| **Record display name** (descriptor `name`) | **no**: `StaticResourceDescriptors` is flat; a language-keyed `descriptors` is collapsed on load to `en`, else the lowest key (`AZ src/graph/descriptors.rs`; run: `{en, ga}` → the English name in the head). `resourceinstance.name` is one `String`. Rebuilt descriptors are computed in `"en"` (`static_graph.rs`; read) | **one string, no language tag**: `resources_*.descriptor`, `tiles.descriptor_name`, the grid, text postings `__descriptor/__name`, link titles in `render_summary` (run) | no parameter anywhere | one string by SQL | **page**: shows the record's `label` field as alizarin renders it in `lang` (the page chose the field, alizarin the language) and prints the head's one name beside the record id |
| **Record description** | as above | one string: `resources_*.descriptor_description`, postings `__descriptor/__description` | no | one string | **page**: the head's (Irish) for `ga`; for `en` the fixture's English from the string table, where there is one. It is not in the head |
| **Link titles** (`render_summary`, hydrate `__cache`) | — | the target's one display name | no | one string | **page**, as record names |
| **Text index** | — | every language of a string is tokenised into the same field's postings; `tf` and `dl` count both; **no language column**; descriptor postings from the one descriptor string (`ros-madair-emit/src/text.rs`; run: `brannoc` tf 2, `reed`, `riada` under one node) | no language filter; none possible without a column | `compileSearch`, `tokenize` | **nothing flips**: a search matches both languages whatever `lang` is. The page works out which language a matched word is in by finding it in each language's value, and says so |
| **Facet bucket label** | — | reads the catalogue's one label | was none; **new** `with_label_languages`, `facet_counts_in_languages` | **new**: `setLanguages` then `compileFacets` | **RM** (run in Chromium: `Óstóir 2, Gabha 1…` / `Innkeeper 2, Smith 1…`) |
| **MCP `browse` label** | — | — | yes, `--lang` (per server, not per request) | server only | — |
| **`find` / the resolver** | — | — | spelling against the ONE display name, plus alias fields read in the first `--lang` language present (`mcp/src/entity.rs`), plus vocabulary labels of every language. Irish: a leading article is set aside; **no demutation, no lemmatisation** (`mcp/src/lang.rs`) | **not in the browser**: the resolver is server-side Rust | the site's search box is `compileSearch`, labelled as such, not `find` |
| **Slugs** | ASCII-only `slugify` | ASCII-only: `Áit` → `it`, `Grúpa` → `gr-pa`; used for the manifest `slug` / `spine_table` and the emit stage's routing key. Two models whose names slug alike (both non-Latin → `""`) would share stage rows (read, not run) | MCP slug: now the manifest's | — | — |
| **Stop list, name-like alias words, plural stem** | — | — | English: `STOP` (`ros-madair-resolve/src/text.rs`; it holds `an`, `a`, `is`, which are Irish words too), `is_name_like` (`mcp/src/entity.rs`: `name`, `alias`, `title`, `epithet`…), the light plural stem | — | — |
| **Term vectors** | — | every label of every language embedded by one model, by default `bge-small-en-v1.5` (English) | — | not exposed to wasm | this head has none |
| **Language of the head** | — | the manifest records none | MCP reads the `lang` column and a sample of tiles at start | the page's `?lang=` | — |
| **Signature** | — | `emit sign` writes `attestations.json` | native `open_layers` verifies | **no verify in the wasm package** (`ros_madair_format::attest::verify_bundle` is wasm-clean but not bound) | the site's head is unsigned and says so; the page can compare each file with the SHA-256 in `manifest.json`, which is not a signature |

## What the bilingual head holds

`make_world.py --bilingual`, then `ros-madair-emit … --text-all-strings` (and the player tier):

| | English | Irish |
|---|---|---|
| tile strings (names in `label`, epithets, rule text, covers…) | the fixture's | the draft |
| event accounts and the seven descriptions ADDED for the Irish world | none: they have no English original (the translator's gloss is in the review table only) | the draft |
| vocabulary: preferred and alternative labels, scope notes, collection names | yes | yes |
| model name (graph `name`) | yes | yes |
| field and field-group names (widget label, card name, in the graph JSON) | yes | yes |
| node `name` | yes | no (one slot; kept English beside the English aliases) |
| record display name and description (descriptors) | **no** | **yes** (one slot: given to the Irish, because it is the text under review and the descriptions are where its inflected forms are. The English name is still in the record's `label` tile; an English description has nowhere to go) |
| text index | tile strings | tile strings, names, descriptions |
| vectors | none | none |

## The tier, as found

The fixture's player tier excludes the Informant model and Person / Secret Notes. **It keeps
Person / Handler, a link into the excluded model**: the tile, the `edges` row and the `redges`
row stay in the player head, so the excluded record's id (`66000000-…-01`) and the fact that
person 1 has a handler are in the files (run: a scan of a player head emitted with the fixture's
own flags finds that id in `tiles_b1…`, `edges_b1…`, `redges_b1…`). No name or text of the excluded model is
there, and `crates/ros-madair-mcp/tests/scene.rs` scans for names only. Whether a link into an
excluded model should be cut with it was a design question for the tier, not decided here.

**Decided since, and built** (`fix/tier-link-cut`; `docs/design/llm-query-resolution.md`, "Links
into an excluded model are cut"): the tier removes a kept link field's values whose target is
known to be a record of an excluded model. Person / Handler declares the Informant model as its
only target, so the field is emptied whole, its tiles are dropped and `tier-graph` removes the
node. The review site's player head no longer adds `--exclude-nodegroup b1600000-…` (it did, so
that nothing of the excluded model was in its files): the fixture's own tier flags are now
enough, and `build_site.py` says so. Its absence scan covers ids as well as names, in the raw
bytes and in the decoded Parquet rows, and was re-run on a head built that way.

## Gaps, plainly

1. A record has one display name and one description, with no language tag. Everything that
   shows or matches a record's name (`find`, link titles, `scene`, the entry table) is in one
   language per head. A second name is reachable only as a field value.
2. The text index does not know the language of a word: no per-language search, and BM25 length
   normalisation counts both languages of a bilingual field as one document.
3. The catalogue's label is one per concept. It is now only a fallback for readers that pass
   languages; `DuckReader::collections()`, `concept_label`, `render_fields` and the default
   `hydrate` still read English-first strings.
4. No reader gives two languages in one answer; "side by side" is two calls.
5. The MCP language is per server (`--lang`), not per request.
6. The wasm package has no hydration and no signature verification; the page does the first with
   alizarin's npm package and does not do the second.
7. Slugs are ASCII-only; the possible stage collision for same-slug models is unconfirmed.
8. Resolver vocabulary (stop list, alias words, plural stem) is English; Irish gets article
   handling only. No demutation and no lemmas, on either side of a match
   (`bench/mcp-scene/results/blind-irish.md` has the probe: 15 of 29 inflected forms as written).
9. Hidden labels do not survive SKOS → head; one scope note per language survives.
10. Term vectors are English-model only and were not built.
11. What alizarin would need is in `docs/alizarin-handoff-bilingual.md`.

## Unverified

- The Irish itself.
- Rows marked **read** above.
- The slug-collision risk; SKOS XML input (the fixture's vocabulary is `SkosCollection` JSON).
- GitHub Pages' handling of Range requests for the head's files was not exercised: the local
  server answers 206, and what duckdb-wasm does on a host that ignores `Range` was not tried.

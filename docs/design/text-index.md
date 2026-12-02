# The native text index

Status: implemented, opt-in. `FORMAT_VERSION` is unchanged (7); a head emitted
without the index is byte-identical to one emitted before it existed.

## Why this reverses an earlier decision

Text search was kept outside Rós Madair on the grounds that "zone maps have no
order to prune text on". That is true of raw text and not of an inverted index:
a postings table sorted by term has an order, a term is one contiguous run of
rows, and Parquet row groups are range-readable shards of that run. The
sidecars (Pagefind for static sites, an SQLite FTS5 file in the Gréasán app)
remain valid and nothing here depends on replacing them. The native index
exists for three things a sidecar cannot give:

1. **It is signed.** The store is a `*.parquet` in the head, listed and hashed
   in the manifest, so the head's signature covers it and a reader refuses a
   tampered or unlisted one.
2. **It is layered.** Overlays are searched together with the base under the
   same shadowing rules as every other store.
3. **It composes.** Text is a leaf of the query IR, so it combines with
   structured filters and hops in one query, and a ranked search can carry a
   structured filter.

## The store

One optional file per model, `text_<graphid>.parquet`, one **posting** per
(term, resource, field) — per (term, resource, field, tile) for a field that
can have several tiles per resource (see `tile_id`):

| column | type | |
|---|---|---|
| `term` | VARCHAR | a token; the sort key |
| `resource_id` | VARCHAR | |
| `graph_id` | VARCHAR | the model; constant per file |
| `nodegroup_id` | VARCHAR | the field's nodegroup, or `__descriptor` |
| `node_id` | VARCHAR | a string node's id, or `__name` / `__description` |
| `tf` | INTEGER | occurrences of the term in that field of that resource |
| `dl` | INTEGER | the field's length in tokens for that resource (over all its tiles) |
| `tile_id` | VARCHAR | the tile the posting came from, for a field whose nodegroup is cardinality-n or nested under a parent nodegroup; NULL for a top-level cardinality-1 nodegroup and for the descriptors |

Rows are sorted by `(term, resource_id, nodegroup_id, node_id)`. `tile_id` was
added inside format 8 (2026-12-01, `docs/design/layer-composition.md`): it is
what lets a stacked reader hide ONE tile's words under a contributing layer.
Where it is set, a resource with several tiles of the nodegroup has one posting
per tile (`tf` per tile; `dl` still the field's whole length), and a reader
sums `tf` over the tiles — the ranked search groups by (resource, field) for
this, and only when a store of the stack has a tile id set (read from the
footers at open) or a layer is contributing; otherwise its statement is the one
it always ran. Where it is NULL the posting is the field's, as before (a top-level
cardinality-1 nodegroup has one tile per resource). A store written before the
column existed reads as all NULL. `graph_id` is a column because a descriptor posting
belongs to no nodegroup, so model scope cannot be read off `nodegroup_id`.

Indexed fields: the resource descriptors `name` and `description` (the values
the `resources_*` entry table carries), plus string nodes chosen at emit —
`--text-fields alias,alias` or `--text-all-strings`
(`TextIndexConfig { descriptors, fields, all_string_nodes, row_group_size }` on
`ClusterConfig::text`). Every language of a localised string is indexed.

No name collides with an existing store glob (`tiles_*`, `edges_*`,
`redges_*`, `concepts_*`, `ordered_*`, `grid_*`, `resources_*`).

Three layout choices differ from the other stores, each for a measured reason:

- **Row groups of 32768 rows**, not 8192. The postings table has far more rows
  than any other store. At 8192 a 9.7M-posting store had 1186 row groups and a
  1.18 MB footer, and a rare-term probe spent more time walking those
  statistics than reading its one row group (5.7 ms, against 2.6 ms at 32768
  with a 0.3 MB footer). A probe then reads one row group, about 0.2 MB.
- **No Bloom filters.** DuckDB writes one per row group for each
  dictionary-encoded column and probes it for any equality filter that min/max
  cannot decide, column by column. Every text query carries `graph_id = …`,
  which min/max never decides, so a reader's first query over HTTP made one
  47-byte request per row group (297 requests, 1.6 s on localhost). `term` is
  the sort key, so its min/max already prune exactly; the filters are off.
- **An out-of-memory sort is retried at 2 threads** (now any stage statement, not
  the postings sort alone). See "Cost".

## Statistics and the tokeniser id: in the footer

BM25 needs the document count and, per field, the document count and total
length. They are in the Parquet footer's key-value metadata
(`rm.text.stats`, JSON), with the tokeniser id (`rm.text.tokenizer`).

Footer metadata rather than reserved rows that sort first, because: the footer
is read anyway to open the file, so the statistics cost no extra request and no
row-group read; reserved rows would overload the posting columns with a second
meaning and every query would have to exclude them; and the footer is inside
the file's hash, so it is signed like the postings. The cost is that the
statistics are not visible to a plain `SELECT *` — they are read with
`parquet_kv_metadata`.

A reader that implements a different tokeniser id refuses text queries on that
head with an error naming both ids. It does not search and silently miss.

## The tokeniser

One function, `ros_madair_handlers::text::tokenize` (re-exported as
`ros_madair_format::text`), used by the emitter and by the query compiler. It
lives in `ros-madair-handlers` because the compiler depends on that crate and
not on `ros-madair-format`; the grid-cell scheme is shared the same way. It
builds for `wasm32-unknown-unknown` (checked).

NFKD; drop Latin-style combining diacritics; lowercase; a token is a run of
alphanumerics; cut at 64 characters. So `ríomhaire` and `Riomhaire` are one
token. No stemming and no stop words: the data mixes Irish, English and Tamil
and neither is language-neutral.

Only the dedicated diacritic blocks are dropped, not every combining mark. In
Tamil the combining marks are the vowel signs and the virama, which are
spelling; dropping them would reduce words to consonant skeletons and merge
unrelated words. They are kept, and they do not break a token.

The id is `rm-fold-1`. Any change to what `tokenize` returns needs a new id,
including a `unicode-normalization` upgrade that changes a decomposition.

## Layers

`text_index` is the layers' postings unioned, each layer minus what a higher
layer supersedes. A base posting for (resource, nodegroup) is hidden when a
**higher layer carries a tile** of that (resource, nodegroup); a descriptor
posting is hidden when a higher layer carries the resource's entry row. The
test is against the higher layers' `tiles` and `resources` keys, not their
text stores. So an overlay that rewrites a field, clears it, or carries no
text index at all still hides the base's stale tokens.

It is the anti-join form `shadow_set_union` uses, with no window over the
base, so a `term = …` filter still pushes into each layer's scan. A unit test
checks a term probe under an overlay reaches 1/20th of the base at most.

A layer that holds resources but no text store for them is not silently
unsearchable. `DuckReader::text_unindexed()` lists such (layer, store) pairs
and every `SearchAnswer` carries the list. With an unindexed overlay, the
resources it touches cannot be found by text (their base tokens are hidden,
rightly) and the answer says it is not exhaustive.

## The L0 rule

Protection is absence. The index is built from the resource stream after the
tier's row cut and under its field cut, so a tiered head's text store has no
token of an excluded nodegroup or model, in the postings or the footer
statistics. Tests assert this on the terms, the node ids, and the raw bytes.

What a tiered index does contain is what the tiered head already carries: the
kept tiles' strings and the descriptors as the entry table has them. If a
model's descriptor template draws on an excluded field, that text is already
in `resources_*`; the index does not add to it and does not remove it.

At query time the reader also drops text rows of its `excluded_nodegroups`
(the union over the stack), so a full base under a tiered overlay cannot
answer text out of the excluded field. A `Text` leaf that names an excluded
field is refused, like the other leaves.

## Query surface

**IR leaf** (`ros-madair-query`):

```json
{"text": {"query": "aonach mo", "mode": "prefix",
          "fields": [{"descriptor": "name"}, "notes"]}}
```

Every term must occur in the resource; terms may be in different fields. With
`mode: "prefix"` the last term matches any token starting with it. `fields`
restricts the match; a plain string is a node alias or path, the object form
names a descriptor. Lowered to one pruned scan per term, intersected, scoped
to the model in scope by `graph_id`. It composes under `All`, `Any`, `Not`,
`OnLink` and `OnBacklink`. It is refused inside `on_tile`, and on a reader
with no usable text index.

**Ranked search** (`ros-madair-duck`):

```rust
duck.search("aonach mo", &SearchOptions { prefix: true, limit: 20,
    fields: vec![], model: None, filter: Some(SearchFilter { .. }) })
  -> SearchAnswer { hits: Vec<SearchHit { resource_id, graph_id, score }>,
                    unindexed: Vec<TextGap> }
```

BM25 (k1 1.2, b 0.75) summed over the matched postings. `df` is counted from
the composed view at query time, so it is exact for what is visible. `N` and
each field's average length come from the footers. **Under layers they are
the per-layer figures added up**, not recomputed: a resource in two layers is
counted twice and a shadowed field still contributes its length. `N` is an
upper bound and `avgdl` an approximation. This moves absolute scores slightly
and never changes which resources match. Ties break on `resource_id`.

## Offline slices

`excise` / `export_offline*` write `text_slice.parquet` beside the slice's
other stores, listed and hashed in the slice manifest. Descriptor postings
are kept for every resource the slice names; field postings only for the
full-grade closure. The footer statistics are recomputed from the rows
written, not inherited. If the source reader's index does not cover
everything it holds, no text file is written and the slice reports itself
unindexed. Cutting a slice reads the whole source text store: postings are
ordered by term, so there is nothing to prune a resource list on.

### Which fields a store indexes (`rm.text.fields`)

Beside the statistics and the tokeniser id the footer lists the `node_id`s the
store indexes, whether or not any resource has a value for them. The statistics
cannot say that (they list only fields with a posting), and a reader needs it to
refuse a request restricted to a field that is NOT indexed — which used to
answer "no hits" — without refusing one for a field that merely has no values.
A request all of whose named fields no layer indexes is refused, naming what is
indexed; one that only some layers' stores cover is answered, with the gap
reported per layer and field. A store without the key (written before it) is
read as indexing the descriptors and the fields its statistics list. Under a
tier the emitter lists only kept fields (`tests/tier_absence.rs`).

**Known gap: an offline slice over-claims.** A slice merges its layers and
models into one store, so `excise` writes the union of what the source reader's
layers index. A field that only SOME source layers indexed is then listed as
indexed by the slice, and a search of the slice restricted to it reports no
gap although the records that came from the uncovering layers were never
searchable in that field. (Cut from a reader with a tier field cut, a slice
carries no list at all, so that an excluded field's node id cannot reach it; it
is then read as an old store is.)

## Not supported

Phrase and proximity search (no positions are stored), stemming, fuzzy
matching, snippets and highlighting. Field paths in `DuckReader::search` are
aliases, not dotted paths.

Positions could be added later as an optional `positions INTEGER[]` column
without disturbing readers, which select the seven columns by name. The cost
would be roughly one integer per token occurrence. It is not built.

The browser reader (`ros-madair-wasm`) exposes the same index. The view
composition, the footer check and the ranked statement live in
`ros_madair_compile::text_search` and are what the native reader runs, so the
two cannot drift:

- `new TextIndex(layersJson)` gives `viewSql` (register `text_index`), `gaps`
  (layers holding records with no index), `footerSql(layer)` / `addFooters(layer,
  rowsJson)` (tokeniser id and statistics), `refusal` / `require()`.
- `Compiler.compileSearch(text, optionsJson, index, …caps)` gives the ranked
  statement; rows are `(resource_id, graph_id, score)`.
- `tokenize(text)` and `textTokenizerId()`.

Checked under duckdb-wasm 1.33 (DuckDB 1.5.4) in Node on the Zipf head: term,
folded term, two-term and prefix searches return the same ids and scores as
`DuckReader::search`. Not checked: a real browser, HTTP range reads through
duckdb-wasm, a layered stack (unit-tested for the SQL only). The browser applies
no tier exclusions, like its query compile.

## Cost

Measured on one 20-core workstation that was also running other builds, so
wall times carry roughly ±15%. Reproduce with `bench/text/` (corpus generator,
case files) and `cargo run --release -p ros-madair-duck --example text_bench`.

**Corpora.** The multihop benchmark corpus has no real text: every name is a
model word plus a unique number (`Person 123`, `lemma20000`). At 1M edges it
gives 1.01M postings over 405k resources and 307k distinct terms, of which
230k occur in exactly one resource and four (the model words) carry nearly all
the repetition; fields are one or two tokens long. It exercises the mechanism
(probe, prune, intersect, scope) and says nothing about ranking. So a second
corpus was generated with a text-like shape (`bench/text/gen_text_corpus.py`):
250k resources, a Zipf vocabulary of 100k words, a title of 2–6 tokens and a
body of about 40. That gives 9.71M postings — the same count as the 10M-edge
multihop corpus, from a sixteenth of the resources.

**Emit.**

| corpus | postings | off | on | index | rest of head |
|---|---|---|---|---|---|
| multihop 1M edges (`--memory-limit 12GB`) | 1.01M | 18.3 s | 31.1 s | 6.0 MB | 63.5 MB |
| multihop 10M edges (`--memory-limit 12GB`) | 10.06M | 301 s | 358–379 s | 60.2 MB | 672.7 MB |
| Zipf 250k (default 512 MB) | 9.71M | 17.5 s | 63–65 s | 69.5 MB | 78.5 MB |
| Zipf 250k (`--memory-limit 12GB`) | 9.71M | | 53.7 s | 69.5 MB | 78.5 MB |

With the index off the head is unchanged: both multihop corpora re-emit to the
snapshot ids they had before this work.

The index is about 9% of a link-heavy head with little text and about 90% of
a text-heavy one, at 6–7 bytes per posting. Most of a posting is its
`resource_id`, a 36-character string; a dense integer id would be much
smaller, but the format has no resource ordinal to use.

Tokenising is not the cost. An emit that tokenises and throws the postings
away takes the same time as one with the index off. The time goes into
staging rows through DuckDB, at 4–13 µs per posting, the same mechanism and
about the same rate as the emitter's other stores. The final sort and write is
under a second per million postings at full parallelism.

**Memory.** Under the default 512 MB cap and DuckDB's default thread count
(20 here) the sort of 9.71M postings ran out of memory; at 2 threads it fits.
The emitter retries an out-of-memory text sort once at 2 threads (7–9 s for
this store), and the bytes do not depend on the thread count: the same
snapshot id came out at 2 threads in 512 MB and at 20 threads in 12 GB. Given
12 GB, the same emit peaked at 6.0 GB resident against 1.0 GB with the index
off. A store several times larger will need `--memory-limit` raised.

Separately, and with or without the index: 512 MB emits of these corpora
failed intermittently in the tiles and summary writes when the machine was
busy, including with the emitter built before this work.

*Update, 2 December 2026 (`fix/emit-memory`).* Those failures, and the text
sort's, had three causes, none of them the index. (1) The emitter left DuckDB at
one worker per core, and every worker pins buffers that cannot spill: 512 MB over
20 workers. The thread count now follows the limit (4 at 512 MB), and the
postings sort above fits at 512 MB without the retry. (2) `summary.parquet` was
one statement holding two join builds and two aggregations at once (more than
400 MB at 1M edges and 20 threads, so it failed when anything else was
resident); it is staged, and fits in 100 MB. (3) A sorted `COPY` of wide rows
pins about two 122,880-row batches per worker; the tile write is now given
only as many workers as its row width allows. The retry at 2 threads described
above is general (any stage statement), and what remains is reported as one
message. Zipf corpus with `--text-index --text-all-strings` after the change,
same snapshot id each time: 69 s and 3.0 GB resident at the machine's default
(2 GB, 16 threads), 70 s and 1.1 GB at 512 MB (4 threads), 80 s and 0.67 GB at
256 MB (2 threads). The rest is in `README.md`, "Emit memory".

**Query, local.** `DuckReader::open_layers`, reader defaults, p50 of 20 warm
runs. Zipf corpus (250k resources, 9.71M postings):

| query | rows | p50 |
|---|---|---|
| rare term (in 3 resources) | 3 | 3.6 ms |
| medium term (in 2.5k) | 2501 | 5.3 ms |
| common term (in 63k, a quarter of the corpus) | 62645 | 23 ms |
| stop-word-like term (in 242k, 97%) | 241963 | 64 ms |
| two-term AND, common + medium | 777 | 11 ms |
| prefix, narrow (`ogset*`) | 3084 | 5.3 ms |
| prefix, wide (`og*`) | 193557 | 70 ms |
| one field only (title), common term | 6950 | 6.9 ms |
| ranked top 20, rare / medium / common term | 3 / 20 / 20 | 7.4 / 9.4 / 21 ms |
| ranked top 20, AND with a prefix (as-you-type) | 20 | 22 ms |
| text AND concept filter, medium / common term | 509 / 12460 | 8.9 / 16 ms |
| ranked top 20 with a concept filter, medium / common | 20 / 20 | 13 / 17 ms |
| the concept filter alone, for comparison | 50000 | 17 ms |

Multihop 1M corpus (405k resources, 1.01M postings): rare term 3.1 ms; the
model word of 77k resources 26 ms; that word AND a number 9.0 ms; prefix
3.3 ms (11 rows) and 7.8 ms (11k rows); ranked top 20 6.1 ms (rare) and 22 ms
(common); text AND a concept filter 11 ms; ranked with a concept filter 14 ms.

Multihop 10M corpus (4.05M resources, 10.06M postings): rare term 5.0 ms;
narrow prefix 5.6 ms; the model word of 768k resources 203 ms; that word AND a
number 44 ms; a prefix matching 111k resources 48 ms; ranked top 20 9.4 ms
(rare) and 168 ms (common); text AND a concept filter 43 ms (1065 rows);
ranked with a concept filter 67 ms. A selective probe barely moves with corpus
size; a term in a fifth of the corpus scales with its postings.

A term probe is pruned to the row groups that hold the term (`Row Groups
Scanned: 1 / 1186` for the rare term, in the earlier 8192-row layout). Cost
grows with the number of postings a term has, which is why there is no stop
word list to hide behind: a query for a word in nearly every resource reads
nearly a whole column.

**Query, over HTTP.** Local range server, a fresh reader, one run each, Zipf
corpus. Opening the head: 26 requests, 0.80 MB (every store's footer; the text
footer is 0.28 MB). Then a rare-term probe: 4 requests, 0.20 MB. A medium
term: 9 requests, 0.21 MB. A term in a quarter of the corpus: 10 requests,
0.51 MB. Later queries reuse what the reader has fetched.

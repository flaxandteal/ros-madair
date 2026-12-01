# alizarin handoff: what a bilingual head needs from alizarin

2026-12-01, against alizarin `2.0.0-alpha.153` (Rust crates and the npm package). Found while
building one English + Irish head and a browser page that renders it through alizarin
(`docs/design/bilingual.md`; `bench/mcp-scene/irish/site/`). Nothing in alizarin was changed.
Each item says how it was seen: **run** or **read**.

## 1. A translatable string read from a map has no stable default language (bug)

`StaticTranslatableString`'s deserialiser sets `lang` to `translations.keys().next()` of a
`HashMap` (`alizarin-extension-api/src/graph/translatable.rs`), so `to_string_default()`, and with
it `StaticGraph::display_name()`, returns a different language from one process to the next for
any string written in two languages. **Run**: six starts of `ros-madair-mcp` on a graph named
`{"en": "Person", "ga": "Duine"}` gave both names. (`get(lang)` in the same file is fine: the
language, then English, then the lowest key.)

Wanted: the default language chosen by rule (English, else the lowest key; or the current
language where one is set), never by map order. Rós Madair now avoids `display_name()`
(`ros_madair_query::graph_name_in`).

## 2. No selector by language on a translatable string in the JS package

`StaticTranslatableString` exposes `translations`, `lang`, `toString()`, `toJSON()`; there is no
`lang(language)` as `StringViewModel` and `WasmStaticDomainValue` have, and `toString()` does not
follow `setCurrentLanguage`. **Run**: `graph.name.lang` is the string `"en"`; `String(graph.name)`
is `Person` whatever the current language. A page that wants a model name, a card name or a
widget label in a language reads `translations[lang]` itself.

Wanted: `lang(language)` with the fallback of `get`, and `toString()` honouring the current
language.

## 3. Resource descriptors are one language after loading

`StaticResourceDescriptors` is flat. A language-keyed `descriptors` (the Arches export form) is
collapsed at deserialisation to `"en"`, else the lowest key (`alizarin-core/src/graph/descriptors.rs`);
`resourceinstance.name` is one `String`; rebuilt descriptors are computed with a hard-coded
`"en"` (`static_graph.rs`, read). **Run**: a resource given `{"en": {...}, "ga": {...}}` reaches
the emitter with the English name only, so a head can hold one display name per record.

Wanted: descriptors kept per language (or at least the choice made by the current language, not
by a constant), so that an emitter could write a name per language. This is the one item that
would also need a Rós Madair format change to use.

## 4. `forDisplayJson(cascade, language)` leaves some values unrendered

**Run** (npm package, wasm backend, no CLM extension registered): for a `reference` node whose
tile holds a list of bare concept ids, the display JSON gives the ids, not labels; for
`resource-instance` / `-list` it gives the target id only; `type` is the graph name in the
default language of item 1 and does not follow `language`; `title` and `descriptors` are absent.
The page therefore labels concept ids through `WasmRdmCache.lookupLabel(collection, concept,
language)` (which does select by language: the language, then English, then its first) and names
link targets itself.

Wanted: concept and resource values rendered to labels in `language` where the vocabulary and
the target are available; `type` in `language`.

## 5. Two vocabulary caches in the JS package

`StaticCollection._ensureInRustCache()` writes into the cache `getRdmCache()` returns, which is
not the one `ensureWasmRdmCache()` returns (**run**: after it, `ensureWasmRdmCache().hasCollection(id)`
is `false`, and `lookupLabel` there is `null`). `getRdmCache` is not exported from the package
root. The page adds each collection to the cache it holds with
`addCollectionFromJson(id, JSON.stringify(collection._toRustCacheFormat()))`.

Wanted: one cache, or the accessor exported and the difference documented.

## 6. Vocabulary detail lost between SKOS and `RdmCollection` (read)

`RdmCollection.name` is a single string (the English `prefLabel`, else the id); `RdmConcept` has
no hidden labels (`skos_to_rdm_collection` drops them) and one scope note per language. Rós
Madair's `concept_labels.parquet` can hold all of these per language, and writes what it is given.

## 7. Node names

`StaticNode.name` is a plain `String` (**run**: a language map is refused on load). That matches
Arches, where the translatable field label is the widget's and the card's. No change asked;
recorded so that a bilingual model is written with cards and widget labels, which is what
`Compiler.schemaLabels()` reads.

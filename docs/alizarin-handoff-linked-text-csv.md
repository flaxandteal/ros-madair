# Hand-off to alizarin: `linked-text` through the CSV loader and the ORM

2026-12-30. Follows `alizarin-handoff-linked-text.md` (closed at alpha 168). These three
gaps and one design question came out of moving cairn-world's text fields to `linked-text` on 168
(`cairn-world`, branch `crew/046-alizarin-168`, commit `2233d2b`). None blocks cairn-world
today: each has a workaround there, listed so you can see what a fix removes.

Line numbers are alizarin at `9a713f53`. "Read" means I read the code; "probe" means
the cairn-world agent observed it at run time and I did not re-run it.

| # | Ask | Evidence | Size |
|---|-----|----------|------|
| 1 | Language columns and the default language reach an extension datatype | read | small, maybe an ABI bump |
| 2 | A handler's coercion error is reported, not stored as a raw string | read | small |
| 3 | `@alizarin/linked-text` registers a view model | read | small |
| 4 | Design question: should `config.models` be an optional restriction, not a required lookup? | read | larger; touches the extension interface |

## 1. A `linked-text` cell is always English

The datatype is multilingual: its value is a `string`'s shape, coercion keeps every
language, and display, search and the link index are per language
(`ext/linked-text/core/src/lib.rs:335-396`). The CSV loader does not get a second
language into it.

- `coerce_value` hands an extension handler the bare cell,
  `Value::String(raw)` (`csv_business_data_loader.rs:376-380`). linked-text reads a bare
  string as English (`lib.rs:335`). The column's language is passed only to
  `resolve_markers`, which linked-text does not use for this.
- So `description (ga)` is stored under `en`. So is a plain `description` column when
  `default_language` is not `en`, where a `string` beside it goes under the default.
- The merge of language columns is for `string` only (`:848`). For any other datatype
  the later column replaces the earlier (`:856`). Probe: `description (ga)` overwrote
  `description`.

**Ask.** For a datatype whose value is texts by language, `alias (lang)` columns and
`default_language` behave as they do for `string`: each column lands under its language
and the columns of one row merge.

**How is yours to choose.** Options I can see:
- The handler declares a capability ("localized text"); for those the loader passes
  `{lang: raw}`, which linked-text's `entries` already accepts, and merges the resulting
  language maps. No change to `coerce`'s signature.
- `coerce` takes the language, as `resolve_markers` does. Cleaner, but an ABI bump.

Passing `{lang: raw}` to every extension handler is not an option: CLM `reference`
expects the bare string.

**Removes in cairn-world:** nothing yet, but it is why BRACE (en + ga) stays on
`string`, and so has no links in its text.

## 2. A coercion error becomes "Unknown datatype … storing as raw string"

`if let Ok(Some(result)) = reg.coerce(…)` (`:376`) drops both `Err(_)` and `Ok(None)`
to the fall-through at `:420-429`, which warns "Unknown datatype" and stores the cell
as a bare JSON string. For linked-text an `Err` is a malformed value or a link whose
model is not in the field's `models`: the author's mistake, with a message that names
it. The loader discards the message, reports a datatype that is in fact registered, and
stores a value of the wrong shape for the node.

**Ask.** `Err(e)` from a registered handler is a diagnostic carrying `e`, on that line
and node, and no value is stored for the cell (or the load fails under a strict option,
as `strict_concepts` does for concepts). "Unknown datatype" is kept for a datatype with
no handler.

**Removes in cairn-world:** no code that I have identified. The cost today is that a bad
link shows up as a misleading warning and a wrong-shaped value, not as a build error.

## 3. No view model for `linked-text`

`@alizarin/clm` and `@alizarin/filelist` put their view models in `CUSTOM_DATATYPES`
(`ext/clm/js/src/main.ts`, `ext/filelist/js/src/main.ts`). `@alizarin/linked-text`
registers the datatype and its render function only (`ext/linked-text/js/src/` has no
view model). cairn-world sets
`A.viewModels.CUSTOM_DATATYPES.set('linked-text', A.viewModels.StringViewModel)` itself.

**Ask.** The package registers one on load. `StringViewModel`'s behaviour is enough for
cairn-world (the stored value is a `string`'s shape); whether it should also expose the
links or the rendered parts is yours to decide.

**Removes in cairn-world:** that one line, and the risk that a second consumer forgets it.

## 4. Design question: must a `linked-text` node enumerate the models it links to?

Raised by the owner. Not an ask yet: we want your view before anything is built.

**What the list does today.** `config.models` maps a model's slug to its graph id.
`resolve_links` needs it to turn `[[place/derry]]` into a resource id
(`resource_id(graph_id, key)`), and a slug the map lacks fails the whole value
(`ext/linked-text/core/src/lib.rs:146-171`). It is there because a handler is a function
of value and config and cannot see the registered graphs. So it is a lookup table that
happens to live in the node's config, and it has to be exhaustive.

**Why exhaustive looks wrong.**
- The tile value is only the text (`coerce`, `lib.rs:380-396`). Ids are worked out again
  at coercion, display and indexing, so nothing stored depends on the list.
- It is the only reason for the layer machinery: the union across layers
  (`merge_node_configs`, ABI 14), cairn-world's graph layer per world layer (44 files),
  and the question of loading a CSV against a layered graph.
- It creates the disclosure problem those layers then solve: naming a closed layer's
  models in an open graph's config tells a reader they exist.
- A new model anywhere means editing every text field that might mention it.

**Where a list is worth having.** As an optional restriction, as a `resource-instance`
node's graphs are: "this field links only to places and people". Rós Madair also reads it
to declare which models a field's links may point at; absent, that becomes "any".

**The proposal.**
- `models` is optional. Present, it restricts: a link to a model outside it is an error.
  Absent, a text may link to any model.
- A slug is resolved to a graph from the models registered in the context, at the point
  ids are wanted.
- A slug no registered model has is a link the reader cannot show: it falls back to its
  label, as settled for a missing target. A reader without a layer then needs no config
  to stay ignorant of it.

**The open point.** How a handler learns the registered models. Two routes we can see:
- Core passes a slug-to-graph map alongside the config to `coerce`, the render functions
  and `index_spec`.
- The handler only parses (model, key, label); core resolves ids afterwards.

Either changes the extension interface. Also to settle: what "slug" means for a graph
not built from a model CSV, and whether two registered graphs may share one.

**Would remove.** In alizarin, the need for `merge_node_configs` on this datatype. In
cairn-world, the per-layer graph layers and their registration, the per-stack graph
variants and the publication restamp. In Rós Madair, nothing: it has every graph of a
head when it emits.

## Not asked

- **Loading a CSV against a layered graph.** A layer's rows belong to that layer, so they
  load against that layer's own description of the model, not against the composed stack.
  cairn-world currently composes the stack's `models` onto a copy of the base graph to
  load a layer's rows; that is cairn-world's to change, not a loader gap.
- Name resolution stays with the consumer, as settled.
- cairn-world refuses a `linked-text` field inside a group, because of how it reads the
  rendered node back. That is its own limit; I have not checked whether alizarin renders
  a nested one correctly.

## Questions

1. For ask 1, should a `{{…}}` embed or a link differ between languages of one value?
   The core allows it; I am only checking the loader need not enforce anything.
2. For ask 2, is `Ok(None)` from a handler meant to mean "not mine, store as raw"? If
   so, the warning text should say that and not "Unknown datatype".

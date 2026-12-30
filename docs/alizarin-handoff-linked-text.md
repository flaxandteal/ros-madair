# Hand-off to alizarin: adopting linked-text in a layered, CSV-modelled world

**From:** Rós Madair (`feat/extend-term-field`, format 8, alizarin pins `=2.0.0-alpha.167`),
cairn-world (`crew/045-alizarin-167`) and the Aonach Mór Responder · 28 Dec 2026
**Audience:** alizarin maintainers.
**Status:** open. Three asks (sections 1 to 3), two questions (section 4), two packaging notes
(section 5). Nothing here blocks a consumer that stays on `string` fields; all of it blocks
cairn-world from moving its text to `linked-text`.
**Update, 29 Dec 2026:** section 2 is done in alizarin's tree, unreleased: commit `983a1ed3`
(extension ABI 14, `merge_node_configs`; linked-text unions `models` and refuses a slug mapped to
two graphs; `register_layered_graph` strict by default). Read, not run by us.
**Update, 30 Dec 2026:** alizarin's hand-back (`notes/handback-linked-text-ask-1.md` in its
tree) answers section 1 in full: `1cd5e233`, `5a3d91c1`, and row generation in its working tree.
Section 3 is declined as written. Our questions on the hand-back are in **section 8**; start
there.
**How this was established:** alizarin source read at `v2.0.0-alpha.167-2-gd2d9e53d` (the local
checkout, which has uncommitted changes in `instance_wrapper_core.rs`; none of the files cited
below). "By reading" means nobody ran it. Figures about cairn-world's data (field and reference
counts) and the npm behaviour in section 5 come from one pass over that repository and were not
re-run. RM does not edit alizarin; it consumes published crates.

**Short version**

All three consumers are on 167. The upgrade itself needs nothing from alizarin. What follows is
about one feature: `linked-text` holds hyperlinked data in a text as real blocks (a link is a
related resource, an embed is a value of its own datatype), and cairn-world wants its prose to work
that way. Its references already use the same syntax and resolve to the same ids. Three things
stop it:

1. **The model CSV loader cannot declare a `linked-text` field.** The datatype is refused, there
   is no column for the node's config, and the rendered node and function declaration have to come
   from somewhere.
2. **A node's `models` map cannot be added to by more than one layer.** Text in a shared model
   links to models that only some layers have.
3. **A link without a model is an error for the whole value.** About 46% of cairn-world's authored
   references are bare names. The ask is that load keeps them as written and the store resolves them on
   display, calling the consumer only for what it cannot settle.

---

## 1. Model CSVs: declare a linked-text field

### 1.1 What exists (167)

- `crates/alizarin-core/src/csv_model_loader.rs:142`, `VALID_DATATYPES`: `semantic`, `string`,
  `non-localized-string`, `concept`, `concept-list`, `number`, `date`, `boolean`,
  `geojson-feature-collection`, `domain-value`, `domain-value-list`, `file-list`,
  `resource-instance`, `resource-instance-list`. Anything else fails validation with
  `invalid datatype "…"` (`:498`).
- `nodes.csv` columns end at `sortorder,graphs`. `graphs` is the only route to a node's config
  and is read for `resource-instance(-list)` only (`:792`); `collection_name` does the same job
  for concepts (`:777`).
- The mutation CSV (`add_node` with `params.config`, `add_function`) lists `linked-text`, `edtf`,
  `url`, `reference`, `duration` and `relative-time` as supported (`docs/llm-reference.mdx:352`).
  So the gap is in the model CSV form only.
- linked-text needs, per field (`ext/linked-text/core/src/render.rs:1`): the source node; a
  `string` node in a **child nodegroup** of the source's; and a `functions_x_graphs` entry
  `{"provider": "linked-text", "mode": "on_render", "nodegroup": …, "sources": […], "nodes":
  {"source": …, "rendered": …}}`.

### 1.2 Why it matters

cairn-world's models are model CSVs, built with `buildGraphFromModelCsvs`. It has 106 `string`
fields that hold references. Moving one to `linked-text` today means leaving the model CSV form
for that model, or patching the graph after the loader, per field, three objects each. The same
allow-list already forces a workaround for `edtf`, which every date in that world uses.

### 1.3 The ask

In order of value:

1. **Accept registered extension datatypes** in `nodes.csv`, plus the core ones the list omits
   (`edtf`, `url`). Validation against the datatypes actually registered is better than a longer
   constant: it stays right when an extension is added.
2. **A way to state a node's config.** For linked-text, the existing `graphs` column would do if
   it were read for this datatype too: each entry is already a model name or graph id, and
   `models` is a map from slug to graph id. Whether the slug is the model's name or needs its own
   spelling (`slug=model`) is yours to decide. A general `config` column (JSON) would cover
   other extensions; RM has no need for it yet.
3. **The rendered node and the declaration, generated.** One `linked-text` row producing the child
   nodegroup, the `string` node and the `on_render` declaration, with a derived alias (for
   example `<alias>_rendered`). Without this, every consumer writes the same three objects per
   field and gets the parent-nodegroup rule wrong once.

If you would rather consumers use the mutation CSV for this, say so and we will take that route;
then the ask reduces to a documented example of the three mutations for one field.

---

## 2. Link targets across layers

### 2.1 What exists (167)

- `ext/linked-text/core/src/lib.rs:116`, `resolve_links`: a link's model must be a key of the
  node's `config.models`, or coercion fails:
  `the node's config maps no model '…' (config "models")`.
- `crates/alizarin-core/src/graph/layered_graph.rs`: a node described by more than one layer keeps
  the **topmost** description whole; only its ontology classes are unioned (`:278`, `:299`).
- A function declared by more than one layer is merged by its provider (`merge_declarations`);
  linked-text unions `sources` and refuses any other difference.

### 2.2 Why it matters

A text field in a model everyone has links to models that only a layer has: in cairn-world a
Session's text names Run Plans, and Run Plans exist in the warden's layer only. References reach
19 models. The base graph is one file shared by every view, so it cannot list a closed layer's
models: naming them tells every reader the layer exists. The consumers' protection is absence
(the data is not in the files a reader gets), so this is a correctness rule for them, not a
preference.

By reading, one overlay can re-describe the node with a longer `models` map, provided it repeats
the base's entries. Two sibling overlays cannot: the topmost replaces the other, and links into the
lower one's models then fail coercion.

### 2.3 The ask

**Union `config.models` for a linked-text node across the layers that describe it**, the way
`merge_declarations` unions `sources`, and refuse the registration if two layers map one slug to
different graphs. A general per-datatype config merge on the extension ABI would be the cleaner
form; a rule for this one key is enough for us.

A test worth writing first, since the above is by reading: base graph with `models: {a}`, two
overlays adding `{b}` and `{c}`, a value linking to all three.

---

## 3. A link without a model

### 3.1 What exists (167)

- `ext/linked-text/core/src/lib.rs:79`, `parse_links`: `[[Name]]` is an error,
  `link [[Name]] needs a model: [[model/key]]`, and it fails the whole value at coercion.
- A link's name is already a display matter: the Derive function leaves each link for the host
  to show, "a link without a label as its target's name" (`ext/linked-text/core/src/render.rs`).
  Core also has a load-time route for a concept written by its label (`resolve_markers`,
  `docs/extension-abi.mdx:79`); we are not asking for that one here.
- The store knows resources by name: `StaticResourceRegistry` implements
  `ResourceDisplayResolver` (id to name and graph, `type_serialization/mod.rs:108`) and
  `ResourceLookup` (`value_cache.rs:114`). Both go from an id. Nothing goes from a name.

### 3.2 Why it matters

Authors write `[[Derry]]`. About 389 of cairn-world's 848 authored references are bare. Today its
build resolves names to `model/key` before alizarin sees the text, which means every consumer
writes its own resolver, and a text written in the running application (the Responder's notes, an
agent's memory in RM) reaches coercion with whatever the author typed: one bare name loses the
entire text.

The store is the right owner. It is the one component that holds the records a reader actually
has, so it resolves against exactly the reader's window: a name whose record is in a layer the
reader lacks finds nothing, with no rule for the consumer to get wrong.

### 3.3 The ask

**A bare link is kept as written and resolved on display by the store, which calls the consumer
only for what it cannot settle.** Load does not resolve.

1. **Coercion and load** accept `[[Name]]` and `[[Name|label]]` and store them unchanged. No
   error, no lookup. This is where a link's name already lives: the Derive function leaves a
   link "for the host to show", and only the host can.
2. **On display**, the host asks the store for resources with that name among the node's
   `models`, in the reader's language first.
   - One match: the part is a link to it, as a `[[model/key]]` link is.
   - None, or several: the host's callback is asked, with the name, the candidates (id, model,
     name) and the node. It returns a `model/key`, or declines.
   - Declined, or no callback: the part is its words. It never fails the text.

Postponing has two costs, and one thing left open. They are stated so they are chosen, not
found later.

- **A bare link is not a related resource until something resolves it.** The node's
  `index_spec` gives targets as `Link` keys from `model/key` alone, with no store. A bare name
  has no key, so it is missing from the value cache's related resources, from
  `resource_links`, and from anything built on them: cairn-world's Mentions, RM's edges. A
  consumer that needs those (a build, RM's emit) has to ask for resolution itself, so the
  resolver must also be callable outside display: one call, a text and a node, giving the links
  with their targets.
- **A name-based link follows the name.** Rename the record, or add a second one with the same
  name, and old text points elsewhere or nowhere. That is how a wiki link behaves and is
  acceptable for prose; it is why a build or an edit may want to pin.
- **Open: what an edit writes back.** When a text is saved in an editor, either the bare links
  stay as typed, or the ones the store resolved are written as `[[model/key|Name]]` and are
  stable from then on. We have no position yet; it does not block the rest.

What this needs that does not exist, by reading:

- **A name lookup on the store**: name (and language) to the resources that carry it, within
  given graphs. The registry has names per resource; it needs the index.
- **The callback's shape** on each binding (a function on the store in JS and Python, a trait
  object natively). RM would use it for renames it knows about; cairn-world for its
  disambiguation rules.
- **The explicit call** described above, on every binding.

What it does not need: any change to `resolve_markers` or to the rule that a resolved value
depends only on the value, node config, language and concepts. Nothing is resolved at
coercion, so batch loads are untouched and the order records arrive in does not matter.

---

## 4. Questions

**4.1 A link to a resource the reader does not have.** A rendered link is a `ValuePart` whose
`value` is the target's id (`crates/alizarin-extension-api/src/rendered.rs`), shown by its label,
else the target's name, else `model/key`. When the target is not loaded, or is outside the
reader's permissions, what does the host show, and does the part still carry the id? The id is
computable from `model/key` by anyone (`resource_id` is a UUIDv5 under a public namespace), so
this is not about secrecy of the id. It is about whether a consumer can ask for such a link to
render as its words only. If there is no such option, we would like one on the render call.

**4.2 Is `index_spec`'s `Link` key for linked-text stable?** RM's emitter (handlers for `number`
and `reference` only, so far) would read a linked-text value's links from it as edges, and its
search text from the handler's search form (links as labels, embeds dropped). Neither has been
run through RM. Tell us if either is expected to change.

For information, no action: RM refuses a `linked-text` declaration in `"mode": "stored"` when a
head is emitted under a tier. Stored rendered text would bake embedded values into a string
field, including values from fields the tier cuts. `on_render` stores nothing and is unaffected.

---

## 5. Packaging

**5.1 Optional native packages under npm 11.6.1.** Installing cairn-world's engine with npm
11.6.1 left out the optional native packages (`@alizarin/napi`, `@alizarin/linked-text-napi`)
without an error, so everything ran on the WASM backend. npm 10.9.4 installed them. Observed
once, not investigated: it may be npm's known optional-dependency bug and not alizarin's
packaging. Worth one check on your side and a line in `installation.mdx` either way.

**5.2 `2.0.0-beta.9` on crates.io.** It is older than the alpha line and sorts above it, so it is
what crates.io shows as the newest `alizarin-core` and what a pre-release requirement without
`=` resolves to. Our pins are exact, so it does not affect us. Yanking it would stop it
catching someone else.

---

## 6. Closed from the previous hand-off

`alizarin-handoff-edtf-skos.md` sections 7 to 9 are answered by 165 and consumed in RM commit
`5ce5133`:

- Optional label shapes are read, so RM's own check of vocabulary files is gone (about 130 lines),
  replaced by `load_collections_reporting` and its `skipped` / `dropped` lists.
- `RdmConcept.hidden_labels` is carried into RM's label table.
- `scope_notes` and `definitions` exist; RM still writes only the first note per language. That is
  RM's to do.

## 7. What each consumer does on its side

So nobody does it twice:

- **cairn-world**: resolves bare names in its build until section 3 lands, then moves its
  disambiguation and rename rules into the store's callback, and calls the resolver from its
  build for Mentions; adds the layer that describes each
  closed model's link targets once section 2 lands; reads rendered text through
  `renderers.renderResource` in its explorer.
- **Rós Madair**: a release built with the linked-text extension; links as edges and the search
  form in the emitter; the stored-mode refusal above stays.
- **Responder**: nothing until RM has that release.

---

## 8. Questions on the hand-back (30 Dec 2026)

Read against `notes/handback-linked-text-ask-1.md` as it stood at 01:26 on 30 Dec, with alizarin
at `8f56a41f` plus its working tree. We read the note and the `model_row` template in
`ext/linked-text/core/src/lib.rs`; we ran nothing. Section 1 needs nothing more from you unless
an answer below says otherwise.

### 8.1 Bare `[[Name]]`: the two positions do not meet yet

The hand-back says: "Resolve it when the text is written and store `[[model/key]]`; don't
resolve it on display." Section 3 asks for the opposite, and that is the direction the project
owner gave us: resolution on display, by the store; nothing resolved at load for now; what an
edit writes back left open. Before either side builds, we need to know what you mean:

1. **What counts as "written"?** An editor saving a text, or also a load (business-data CSV,
   JSON, a layer's tiles)? If load counts, it is the case the owner asked to postpone, and it
   needs the store at coercion and an answer for a name whose record arrives later in the batch.
2. **Who resolves at write?** Alizarin's store, with the name index and the consumer callback
   section 3.3 describes, or the consumer before the text reaches alizarin? The second is what
   exists today and is what we were asking to stop doing three times over.
3. **What happens to a bare name that reaches coercion anyway?** Today it fails the whole
   value. An agent's note or a responder's field entry will contain them. Does it stay an
   error under your recommendation?
4. **What is the objection to display?** We can guess three: a link that is not in
   `index_spec` is not a related resource; a name-based link moves when a record is renamed; a
   lookup per link on every render. We listed the first two as accepted costs in 3.3. If it is
   one of these, or something else, say which, because it changes what we would propose.
5. **Would this middle course do?** A bare link is legal in a stored value. Display resolves
   it through the store. A write through an editor pins the ones the store resolved to
   `[[model/key|Name]]`. Load never resolves. That gives you stable stored links wherever a
   person saved the text, and gives us text that does not fail.

### 8.2 The generated field, under layers

6. **A layer that adds a child to a base text field.** The declaration's sources are the row
   and "every row under it" at the time the base CSV is built. If a layer's model adds a field
   under `body` and the text embeds it (`{{#.gm_note}}`), how does that nodegroup become a
   source? `merge_declarations` unions sources across layers, but the layer's CSV has no
   `body` row to generate a second declaration from. Does the layer restate the row, or is
   there another way?
7. **Does `{descendants}` reach child nodegroups at any depth,** or only the row's direct
   children? The Derive function reads embeds at any depth.
8. **An embed from the top (`{{#field}}`)** names a node that is not under the row. Is its
   nodegroup a source in the generated declaration? If not, does the embed render as written,
   or does a model CSV user have to give the declaration by hand for that field?

### 8.3 The generated node, for a consumer that indexes

9. **What are `<alias>_rendered`'s `searchable` and `exportable`?** RM builds its search and
   export from the graph. In `on_render` mode no tile exists, so nothing should be indexed, but
   the node is in the graph and RM will see a `string` field that is always empty. We would
   rather it were marked so than special-case the name.
10. **Is there a way to recognise a rendered node other than its alias?** RM already refuses a
    `linked-text` declaration in `stored` mode under a tier (section 4). To treat rendered nodes
    correctly it reads the declaration's `nodes.rendered`. Confirm that stays the contract.

### 8.4 Smaller points

11. **`models` as graph ids.** Probably fine for cairn-world, whose build knows every graph id;
    we will confirm. One thing to pin down: is a model CSV graph's id still
    `uuid5("skeleton", name)` under the loader's namespace, so a build can compute a target's id
    without loading that model first?
12. **The mapping id change.** RM reads declarations by their config, not by the
    `functions_x_graphs` id (checked by search, not by test). A rebuilt graph's bytes change,
    so RM's pinned snapshot ids will change at 168, as they do at every bump. No action.
13. **Crates.** RM is native Rust. Will `alizarin-linked-text-core` be published to crates.io
    at 168 with the rest, pinned `=` to the same `alizarin-extension-api`? RM cannot take it
    from a path.
14. **Still unanswered from the first round:** 4.1 (a link to a resource the reader does not
    have), 4.2 (whether `index_spec`'s `Link` keys and the search form are stable), and the two
    packaging notes in section 5.

---

## 9. After round 2 (30 Dec 2026)

Read against the hand-back's "Round 2" and alizarin at `1d1ae3ca`. Nothing run.

**Section 3 is superseded.** The owner's decision, as the hand-back records it: alizarin
resolves no names, at load, display or edit. A bare `[[Name]]` is admissible, kept as written,
not a link, and shows as its words. Turning a name into `[[model/key]]` is the editor's or the
build's job. So the name index, the callback and display resolution in 3.3 are withdrawn. The
one change left on your side is that coercion stops failing on a bare name; at `1d1ae3ca`
`parse_links` still returns "needs a model", so that is not built yet.

What this moves to us: RM resolves a name at entry where it has an editor or an agent writing
(`remember`), and cairn-world keeps its build-time resolver for good, not until a release.
Section 7's cairn-world line is wrong on that point now.

**Our view, where you asked for it or proposed something:**

- **8.2.6, `{"under": "<alias>"}` as a source.** Yes. cairn-world's layers add fields under
  shared text fields, and restating a declaration per layer is the kind of step that gets
  missed. Owner's call.
- **8.2.8, extra embed sources named in the row's config.** We cannot tell you which top-level
  embeds are common: none of our texts has an embed yet. Every one of cairn-world's 848
  references is a link. Do not build it on our account. What we would ask for instead is small:
  under a lazy load, an embed whose nodegroup was not fetched should not render as nothing,
  silently. Rendering it as written, as an unknown path does, would let a reader see what to
  fix.
- **8.3.9, `issearchable: false` on the rendered node.** Yes, please. Not in the template at
  `1d1ae3ca`.
- **4.1, a target the reader lacks.** Settled by the owner on 30 Dec, replacing what stood
  here: **the label is the fallback**, and a separate fallback field is postponed. Reason: the
  key is in the stored value, which the reader already has, so a third field would hide nothing;
  it would only vary the wording. So no new syntax. By the hand-back's own answer (round 2,
  4.1) the label is already what shows for a target the reader lacks, so what is left is small:
  - a link with no label and no showable target shows its key without `model/`, where it shows
    `model/key` today;
  - whether that is drawn as a link stays the host's decision, since only the host knows a
    reader lacks access as opposed to a record not being loaded yet.
- **8.4.11.** Noted, and worth a line in your docs: a model's graph id is under alizarin's
  fixed namespace, not the one passed to the loader. We had assumed the loader's.
- **5.1.** cairn-world's engine does list the native packages as optional dependencies, so your
  reading is the likely one. Ours to work around; no action for you beyond the doc line.
- **5.2.** Understood. Withdrawn.

---

## 10. After round 3 (30 Dec 2026)

Read against the hand-back's "Round 3" and alizarin's working tree after `1d1ae3ca`. Nothing
run. No new asks. Sections 1 to 3 are closed on your side once this is committed and released.

Still open: a top-level embed under a lazy load rendering as nothing. The fallback's spelling is
no longer open: see 4.1 in section 9, the label serves and a third field is postponed.

What round 3 gives RM to do at 168, so it is on record:

- **Transient nodes.** The emitter leaves out any node where `StaticNode::is_transient()` holds:
  no column, no facet, no search entry. An alias beginning `@` has not been through RM's alias
  handling (column names, `extend`, the MCP tools' field lists); that wants a test before the
  bump, not after.
- **Stored rendered text.** Core now refuses anything but an `on_render` declaration filling a
  transient node. RM's own refusal stays, because a hand-written `stored` declaration into an
  ordinary `string` node is still possible.
- **Bare names** reach RM as plain words with no edge. RM resolves at entry where it has a
  writer, and writes `[[model/key|Name]]`.
- **ABI 14**: the handlers crate is rebuilt against 168.

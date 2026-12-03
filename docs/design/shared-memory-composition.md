# One field, several memories: how single-valued fields should compose

*2026-12-03. An options paper for the owner. Nothing here is built except where it says "already
there". It follows finding 2 of `bench/memory-probes/intelligibility/RESULTS.md` and sits beside
`layer-composition.md`, whose per-layer mode is still provisional.*

## The problem

Three players each kept a memory layer. All three wrote a `description` on Brother Alder, a
record of the published base. `description` holds one value. Stacked, the reader composes a
single-valued field group to ONE tile, the topmost layer's (`manifest.compose.single_nodegroups`,
alizarin's own rule). So:

- two of the three descriptions are not shown by `get` or `scene`;
- their words are not in the composed text index: `query NPC text "knock"` finds Alder on one
  layer alone and not once another layer is stacked above it;
- which one survives depends on the order of `--layer`.

The same happens to any single-valued field of a shared record, typed ones included (a purse, a
hex, a status). In the probe one reader answered "I do not know" to a question whose answer was
in a description the stack had hidden.

Two things this paper is NOT about, so they are not mistaken for it:

- **Parallel records.** Most of what the probe called stale copies (three purses per character)
  are three separate records, one per layer, not three values of one field. Nothing below
  merges records. They are now flagged (`also_new_in`) and dated; making them one record is a
  question of identity, and a separate decision.
- **List-valued fields.** They already compose by union: every layer's entry is shown, and is
  now attributed.

## What is already there (built 2026-12-03, `docs/design/mcp-remember.md`)

- Every remembered value says which layer it is from, and a layer has a short label.
- Each remembered layer carries its facts' times and notes (`memory_facts.parquet`).
- On a record where a higher layer's value hides another layer's, `get` and `scene` say so:
  `"not_shown": [{"layer", "fields", "at"}]`. The reader learns THAT two other layers hold a
  description and when each was written. It is not given their text, and cannot search it.
- The server already holds the hidden values in memory (it reads each memory layer's own tiles
  to attribute them). Printing them is a few lines; it was left out because it is option (a).

So the silent part of the failure is fixed (the reader is told), and the loss is not.

## The options

For each: what a reader of the stack sees; what a fixed query sees (a query written in advance,
by a program, expecting the field to behave as the model declares); whether a reader built
before the change still works; whether the files change; what happens to alizarin's rule (a
single-valued field group collapses to its topmost tile); the cost of a read over HTTP.

### (a) Keep top-wins; show the hidden values as alternates; index their text

The stack composes as now. `get` and `scene` add, next to the value shown, the other layers'
values with layer and time. The text index also answers for the hidden text.

| | |
|---|---|
| reader sees | the top value as now, and `alternates: [{value, layer, at, note}]` |
| fixed query | the field still has ONE value, the topmost layer's, still order-dependent. A text search can now return a record whose shown value does not contain the words, so the result must say it matched in an alternate |
| old readers | unaffected: they show the top value and nothing else |
| format | none for showing. Searching needs no new file either (each layer already indexes its own text), but the reader must expose a second, uncomposed view of the upper layers' postings |
| alizarin's rule | kept. Alternates live beside composition, not in it. A publisher who composes before emitting loses them (alizarin drops the hidden tiles) |
| HTTP | showing: one small read per memory layer for the record (the fact store, 6 to 10 kB here, and the layer's tiles; a whole memory layer of the probe is 100 to 150 kB). Searching: one more scan of each UPPER layer's postings, without the anti-join; the base is not touched |

Already there: the notice, the layer, the time, and the values in the server's memory. To
build: print the values (subject to the tier, as now); the uncomposed text view in
`ros-madair-duck` and `ros-madair-compile` (and the browser reader); a ranking decision (do
hidden words score like shown ones).

Weakness: the value in the field's place is still an accident of stack order. Three readers
with three orders see three "main" descriptions.

### (b) Newest wins, by the time the fact was remembered

The value shown is the one remembered last, whatever the stack order.

| | |
|---|---|
| reader sees | one value, the same under every order |
| fixed query | one value, stable. But the filters and facets must pick the same winner as `get`, so every layered view has to compare times, not positions |
| old readers | compose top-wins and so give a DIFFERENT answer for the same stack, silently, unless the rule is declared in the manifest. A declared rule is a new manifest key: a reader that does not know the key recomputes another snapshot id for a signed layer and refuses it (inferred from how the id is computed; not tested) |
| format | the times are already in `memory_facts.parquet`. The rule needs a declaration (above). No new data file |
| alizarin's rule | broken on purpose: a LOWER layer's tile can now hide a higher one's. `layering::hides` is built on "each layer hides what is below it"; that shape goes. alizarin has no notion of a tile's time |
| HTTP | every query that touches a single-valued group shared by memory layers joins those layers' fact stores. Small files, but one more read per layer per query |

Trust: the time is the writer's own clock, signed by the writer. Any writer can claim any time,
and honest clocks differ. Newest-wins gives the field to whoever claims the latest time. The
base has no time at all, so a rule is needed for it (always loses? always wins?).

It also does not do what it seems to. It would not have fixed the purses (they are parallel
records). On Alder's description it still shows one text and drops two; it only makes the
choice stable. And "remembered last" is session time, not world time: a note written late about
an early event wins over a note written early about a late one.

### (c) A single-valued field becomes a list when contributors differ

Among memory layers, single-valued tiles do not hide each other: all survive, each attributed.

| | |
|---|---|
| reader sees | every layer's value of the field, with layer and time; nothing dropped |
| fixed query | a field the model declares single now returns several values. Equality matches if ANY layer's value matches; a facet counts the record once per distinct value; a sort on the field is ambiguous; a program that reads "the" purse gets three. All text is searchable with no new index (the postings are already per tile) |
| old readers | compose top-wins: a different answer, as in (b), and the same declaration problem. Two contributing layers that today mean "the upper corrects the lower" would change meaning unless layers say whether they are peers or successors |
| format | no data file. A declaration in the manifest (who is a peer of whom), with the cost in (b) |
| alizarin's rule | broken: a record with two tiles in a single-valued group is one alizarin would collapse, and `hydrate` on such a record is untested here. Compose-before-emit and stack-at-read give different records by design |
| HTTP | cheaper than today if anything (one anti-join fewer between memory layers) |

A layer must still be able to stand in for the BASE's value (that is what `"replace": true`
does today), so the rule is "hides the published value, not a peer's". That needs the reader to
know which lower layers are peers.

Already there: the attribution (layer, time, note per tile) without which a list of three
descriptions would be unreadable.

### (d) No shared single-valued prose: remembered prose goes to a list-valued note

Single-valued fields of a published record are the publisher's. What an agent has to say about
a published record in prose goes to a list-valued field of that record (a `notes` group: text,
several entries), where entries from several layers sit side by side as list entries already do.

| | |
|---|---|
| reader sees | the published description, untouched, and under it each layer's notes, attributed and dated. Nothing hidden, nothing order-dependent |
| fixed query | a single-valued field always means what the publisher wrote. Notes are a field of their own, asked for by name. Every note is in the ordinary text index, per tile |
| old readers | nothing changes for them |
| format | none |
| alizarin's rule | kept: list entries with distinct tile ids all survive, which is alizarin's rule too. Compose-before-emit gives the same record |
| HTTP | nothing beyond what a contributing layer costs today |

Costs, stated plainly:

- **The models must have the field.** The Cairn models do not: of NPC, PC, Event, Place, Group
  and Relic, the only list-valued text field is `PC.scar_note`. The publisher adds a notes group
  to each model (a model change in cairn-world, and a re-emit of the base).
- **`remember` must enforce it**, or agents will keep writing descriptions (the second session
  run showed fields go unused until the tool points at them). That is a refusal: `"replace":
  true` on a text field of a published record is refused with "add a note instead". It removes
  a thing that works today for a lone agent (correcting the base's description in its own view).
  It could be a server option for layers meant to be shared.
- **It covers prose only.** A purse is a number; it cannot go in a notes list and stay a number.
  Typed single values on shared records stay top-wins, with `not_shown` saying so.
- A record a layer made itself keeps its own description (one writer). If parallel records are
  ever merged, their descriptions meet the same problem.

### (e) Tile union as the one rule, a layer marking what it restates

The candidate already recorded in `layer-composition.md`: every layer composes by tile, and a
layer marks the `(record, field group)` pairs for which its tiles are the complete set.

By itself it does not answer this question. Under tile union a single-valued group still
collapses to its topmost tile, so the outcome is today's. It becomes an answer only if the mark
is made the ONLY way to hide: then an unmarked description coexists with the others (the outcome
of (c), with (c)'s effect on fixed queries), and a marked one replaces everything below (today's
outcome, order-dependent again between two layers that both mark).

| | |
|---|---|
| reader sees | per pair, either (c) or today's, as each writer chose |
| fixed query | as (c) wherever nobody marked |
| old readers | cannot read the marks; a format change (a marks store or a tile column), and probably the version bump |
| format | yes |
| alizarin's rule | alizarin would have to learn the mark for the two routes to agree |
| HTTP | as a contributing layer today; the tile-keyed anti-join already dominates |

One flaw specific to memory: a mark says "hide everything below me". An agent that marks a
correction means "hide the PUBLISHED value I saw", not "hide my peers", whom it never saw. The
mark would have to name what it stands in for. That already exists for list entries: a fact
written under the base tile's own id replaces exactly that tile. Writing single-valued
corrections the same way (under the published tile's id) is the smallest version of (e), and
needs no format change; two peers that both do it still collide, visibly, on one id.

(e) is worth deciding for its own reasons (a layer that adds to some lists and corrects others;
removal). It should not be chosen as the answer to this.

## Side by side

| | reader loses text | fixed query stays single | order matters | old readers | format | alizarin agrees |
|---|---|---|---|---|---|---|
| today, with `not_shown` | yes, and is told | yes | yes | n/a | n/a | yes |
| (a) alternates | no | yes | yes, for the value in the field's place | fine | no | yes |
| (b) newest wins | yes | yes | no | differ silently, or refuse | declaration | no |
| (c) list | no | no | no | differ silently, or refuse | declaration | no |
| (d) notes list | no (prose) | yes | no (prose) | fine | no | yes |
| (e) restate marks | depends | depends | depends | cannot read | yes | only if it learns |

## Recommendation

**(d) for prose, with (a)'s display for what remains single-valued and shared.** Remembered prose
about a published record is an annotation by one agent; storing it as a list entry is what it
is, and it is the only option in which nothing is hidden, a fixed query still means what the
model says, old readers are untouched, the files do not change and alizarin's rule is kept.
For the collisions (d) cannot remove (typed single values, and prose where the model has no
notes field yet), print the hidden values as alternates: the layer, time and value are already
in the server's hands, so that half of (a) is nearly free. Leave the text half of (a) until
someone shows it is needed once prose has moved to notes.

Not (b): it trusts clocks no one checks, breaks the shape the layered views are built on, and
still drops two texts out of three. Not (c) as a general rule: it makes a declared single value
plural for every fixed query. (e) on its own merits, later.

Order of work if this is accepted: (1) print alternates in `get` and `scene` (MCP only); (2) a
notes group in the Cairn models; (3) `remember` refusing `"replace"` on a published record's
text field when the server is told the layer is to be shared, pointing at the notes field.

## What I am least sure of

- **Whether agents will use a notes field well.** The capped-text run suggests they restructure
  when refused; it does not show that a list of short notes from three agents reads better than
  one long description. That needs a probe like the last one, with (d) in place.
- **That refusing `"replace"` on prose is acceptable.** A lone agent correcting a wrong
  published description in its own view is a real use, and (d) takes it away where it is
  enforced. Making it an option per server may just move the problem to whoever forgets the
  option.
- **Typed values.** I recommend leaving them top-wins with alternates shown. If the owner's real
  case is "the current purse of a shared character", that is a newest-wins need, and then the
  honest question is (b) for typed fields only, with its clock problem.
- **The old-reader statements for (b), (c) and (e)** rest on reading the code (the snapshot id is
  computed from the manifest as the reader's own types re-serialise it), not on a test.
- **How much of the probe's loss this addresses.** Little, by the probe's own count. Of 28 wrong
  answers on stacks, 6 were missing provenance (now addressed), 3 were a stale purse chosen among
  parallel records (no option here touches those), 12 were facts no layer held. The hidden
  description is described in the findings for one answer and has no row of its own.

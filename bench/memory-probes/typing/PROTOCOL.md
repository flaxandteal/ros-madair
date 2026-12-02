# Typing probe: do independent models type the same fact the same way?

Written and committed before any participant was run. Changes after that point
are separate commits and are listed in `RESULTS.md`.

## Question

The theory under test: if agents that record facts are held to the classes and
properties of a known base ontology (CIDOC-CRM, with CRMinf for claims and
beliefs), free addition of fields is tolerable, because different agents will
type the same fact the same way, so one query on class and property finds every
agent's record of it. This probe measures whether independent models do choose
the same class and property for the same fact. It measures nothing else: no
server, no storage, no retrieval engine.

## Inputs

- `facts.json`: the 29 ledger facts of `bench/mcp-scene/session/LEDGER.md`,
  each restated as one sentence **by the author of this probe**, with a short
  cast list in plain words. `coverage` (field 15 / part 3 / none 11) and
  `reference_fields` are taken from the per-fact table of
  `bench/mcp-scene/session/RESULTS-2.md`.
- `ontology.json`: built by `build_ontology.py` from the official RDFS of
  CIDOC-CRM 7.1.3 (`https://cidoc-crm.org/rdfs/7.1.3/CIDOC_CRM_v7.1.3.rdf`) and
  CRMinf 1.0 (`https://cidoc-crm.org/extensions/crminf/rdfs/1.0/CRMinf_v1.0.rdf`),
  both fetched 2026-12-02; sha256 of each file is in `ontology.json` `meta`.
  The Cairn models use 7.x identifiers (P177, P183i), which is why 7.1.3 and
  not a 6.2 copy already on disk. 90 classes (76 CRM: the 81 of the text less the five
  primitive classes the RDFS leaves out; 14 CRMinf), 342 properties.
- `cairn_fields.csv`: the Cairn models' fields, flattened read-only by
  `build_cairn_fields.py` from `cairn-world/worlds/cairn/model/*.csv`
  (204 fields, 21 models).

## Participants and conditions

`participants.json`: 18 participants, 6 per condition: 2 Sonnet, 2 Haiku,
1 Opus, 1 Fable (the launcher's model names). Each is a fresh subagent whose
whole instruction is: read one prompt file, write one answer file, use no other
tool. The prompt is `prompts/cond<N>.md`, rendered by `build_prompts.py`:

1. **From memory**: type with CIDOC-CRM / CRMinf; no list.
2. **Closed list**: the same, with every class and property identifier and
   label of `ontology.json`, and told to use only those.
3. **Existing schema first**: given `cairn_fields.csv`; use an existing field
   where one fits, otherwise declare a new field typed from the closed list.

Isolation is by instruction, not by a sandbox: a subagent could read other
files. It is not given this brief, the repository path or the other answers,
and each has its own directory. No participant is re-run. An answer that does
not parse as JSON gets one mechanical repair (drop anything outside the
outermost braces); if that fails it is malformed, stays in every denominator,
and agrees with nobody.

## Normalisation (all of it mine; none is done by a participant)

- An identifier is resolved **by its code** (`E21`, `P107i`, `J4`). A code not
  in `ontology.json` is "unknown" and is kept as an opaque token (it can still
  equal itself). A known code with a different name is counted as "label does
  not match code" and compared by code.
- Object literal kinds `text`, `number`, `date` are compared as themselves.
  `term` is compared as `E55_Type`. The primitive classes E59 to E62, E94, E95
  (in the CRM text, absent from the RDFS) are read as the matching literal
  kind and counted, not treated as unknown.
- **Inverse normalisation**: a statement written with an inverse property
  (`P107i`) is turned round to the forward property with subject and object
  swapped. Figures "as written" skip this step.
- Condition 3: a statement that uses an existing field is given that field's
  typing from `cairn_fields.csv`: (class of the model, or of the enclosing
  group field; the field's property; the field's class). A new field is
  (class of its model; its property; its object). Validity in condition 3 is
  counted only for new fields: the existing schema's own typing (which has
  eleven `cairn:` properties outside CIDOC) is not the participant's.

## Validity

Per statement typed by the participant: a class or property code not in the
ontology; domain violated (subject class is not the property's domain or a
subclass of it); range violated (object class not the range or a subclass; or
an entity where the range is a literal). A literal given where the range is a
class (a name as text on `P1_is_identified_by`) is counted separately, as it
is a common shorthand and not a wrong choice of vocabulary.

## Aligning statements across participants

Participants split a fact into different numbers of statements. Three rules,
all reported; the first is the primary one:

- **Core rule.** The prompt asks each participant to mark exactly one
  statement per fact as the core. Two participants agree on a fact if their
  core statements agree. (No core marked: the first statement is used and the
  defect is counted.)
- **Any-overlap rule.** They agree if any statement of one agrees with any
  statement of the other. Generous: a shared naming triple counts.
- **Jaccard.** Size of the intersection of their sets of distinct statements
  over the union. Strict: differing decomposition lowers it.

The three facts where the choice of rule moves the result most are shown in
the results.

## Agreement

For each condition, fact and pair of participants (15 pairs per condition),
agreement on the **property**, on **(subject class, property)** and on the
**triple (subject class, property, object class or literal kind)**. Reported:
the pairwise rate (mean over the 29 facts of the share of agreeing pairs) and
the share of participants holding the most common core answer.

**Lifting.** Let `d(x, a)` be the length of the shortest chain of
`rdfs:subClassOf` (classes) or `rdfs:subPropertyOf` (properties) from `x` up
to `a`, 0 if `a = x`. Two identifiers agree

- at **level 0** if they are equal;
- at **level k** (1 and 2 reported) if some `a` has `d(x, a) <= k` and
  `d(y, a) <= k`;
- at **any common ancestor** if some `a` is an ancestor-or-self of both; for
  classes `a` may not be the root `E1_CRM_Entity`. Properties have no root, so
  no exclusion. This level is reported apart: it says only "same top branch".

Literal kinds and unknown identifiers agree only when equal. A triple agrees
at a level when each of its three parts does.

## Reference typing

For the 18 facts with `reference_fields`, the Cairn field's (subject class,
property) after inverse normalisation is the reference. Reported: the share of
participants with any statement, and with the core statement, that agrees with
a reference, exactly and at level 2.

## Condition 3 only

How often the core statement uses an existing field; how often a pair's core
statements are the same existing field; for the facts with reference fields,
the share of participants using at least one, all, and as core; for the facts
with no field, the new fields declared (listed, and scored by the general
agreement figures on their typing).

## The practical test

For each fact and condition the **query** is the (subject class, property)
pair, inverse-normalised, held by the most core statements (ties: the pair
that retrieves more participants, then alphabetical). Counted:

- core, exact: participants whose core statement has that pair;
- any, exact: participants with any statement of that fact having that pair;
- any, with subsumption: participants with any statement whose subject class
  is the query class or a subclass of it and whose property is the query
  property or a subproperty of it (what an RDFS-aware store would return; it
  does not lift the stored statement upward past the query);
- the same for a property-only query;
- an upper bound: the best pair found anywhere in the statements (often a
  naming triple that does not carry the fact; shown to bound, not to credit).

The sum over facts, out of 29 x 6 = 174 per condition, is the number the
theory needs. A query "retrieving" a participant means only that the
participant stored a triple of that shape for that fact; whether the triple
holds the fact's content is not judged.

## Splits and noise

Every figure is given for all 29 facts and for field / part / none. Same-model
pairs (2 per condition) and cross-model pairs (13) are shown apart for the
core figures. A 95% bootstrap interval over facts (2000 resamples) is given
for the headline rates. With 29 facts and 6 participants a difference between
conditions of under about 15 percentage points in a pairwise rate should be
read as noise unless the intervals say otherwise; with 3 facts ("part") no
difference means anything.

## Running

    python3 -I build_ontology.py <CIDOC_CRM_v7.1.3.rdf> <CRMinf_v1.0.rdf> > ontology.json
    python3 build_cairn_fields.py "$CAIRN_MODEL_DIR" > cairn_fields.csv
    python3 build_prompts.py
    # one fresh subagent per row of participants.json, see launcher.md
    python3 analyze.py "$TYPING_RUN_DIR" > tables.md

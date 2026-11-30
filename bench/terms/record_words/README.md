# Record-derived words per concept (spike)

Question: can the words of the records filed under a concept stand in for
synonyms nobody maintains? (bonn's "distinctive words from filed records",
which the AAT spike could not test because that extract has no records.)

`record_words.py <head_dir>...` reads a head's Parquet directly. For each
concept field, each concept gets the terms distinctive in the name +
description of its records, relative to the other records that have the field
(weight = support × ln(lift)). 5-fold cross-validation asks whether a held-out
record's text is assigned to its concept; "masked" removes the label's own
words from the text first, so it measures only what the labels could not match.

Run on the seven Chennai kit heads (`AonachResponder/chennai-kit/heads`, read
only; format 6, which does not matter here):

- `results/chennai-raw.txt`: support ≥ 2, no significance test.
- `results/chennai-gated.txt`: support ≥ 3 and G-test ≥ 10.83 (p < 0.001), plus
  the per-field rule "publish only if masked held-out accuracy beats always
  answering the commonest concept".

| Field (head) | Records / concepts | Majority | Label words | Record words, masked (gated) | Gate |
|---|---|---|---|---|---|
| role_titles (contact) | 468 / 12 | 0.22 | 0.34 | 0.48 | publish |
| service_roles (insurer) | 27 / 6 | 0.56 | 0.95 | 0.74 | publish |
| the other 9 fields with ≥ 20 records | | | | 0.00–0.87, all below majority | withhold |

What it shows:

- Where the record text is about the concept, the words are the right kind:
  Doctor → gp, registrar, triage; Paramedic → ambulance; Port operative →
  crane, container, quay; Police station → gardai, staisiun; School → scoil.
  The last two are Irish names for English-labelled concepts, which no general
  knowledge on the caller's side would supply.
- Where it is not (construction taxonomy, heritage status, duty status), the
  ungated method emits noise, including personal and place names, and scores
  below the majority baseline. The significance test removes almost all of the
  noise and the per-field rule withheld all nine such fields.
- The gate costs recall on small samples: with 27 records, Hospital → ospideal,
  beds, helipad (present ungated) falls under the support threshold.

Limits:

- The Chennai/Aonach text is synthetic and generated from templates keyed on
  the concept, so the association is partly there by construction, and
  held-out records share templates with training ones. `building_head` has 20
  distinct texts across 267 records; its 0.87–1.00 figures are an artefact.
- Tiny: the two publishable fields have 468 and 27 records.
- Descriptors only (name, description); string fields in tiles are not read.
- Not tested: a real inventory, hierarchy (these vocabularies are flat), cost
  at scale, or use inside the resolver.

If built: the words must be derived per tier from the text that tier contains,
with a minimum support, because they copy record content into a
vocabulary-level file (the raw run surfaced people's names).

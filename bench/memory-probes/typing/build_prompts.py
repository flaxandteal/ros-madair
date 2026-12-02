#!/usr/bin/env python3
"""Render the three condition prompts from facts.json, ontology.json and
cairn_fields.csv. Usage (from this directory): python3 build_prompts.py
Writes prompts/cond1.md, prompts/cond2.md, prompts/cond3.md.
"""
import json, os

here = os.path.dirname(os.path.abspath(__file__))
F = json.load(open(os.path.join(here, "facts.json")))
O = json.load(open(os.path.join(here, "ontology.json")))

INTRO = """# Task

You are recording what was learnt during a tabletop role-playing session into a
knowledge graph. Below are 29 facts, each as one sentence a player heard at the
table. For each fact, write the statement or statements you would store.

Work from this text alone. Do not use any tool, file or other source to look
anything up; nothing else is needed and there is no trick.
"""

CAST = "## Who and what is named\n\n" + "\n".join("- " + c for c in F["cast"]) + "\n"
FACTS = "## The facts\n\n" + "\n".join(f"- **{f['id']}** {f['sentence']}" for f in F["facts"]) + "\n"

STATEMENT = """A statement is one triple: a subject of some class, one property, and an object
that is either of some class or a plain value. If a fact needs an intermediate
thing (an event, say), give each triple as a statement of its own. Use as many
or as few statements per fact as you judge the fact needs.

In each fact mark exactly ONE statement `"core": true`: the single triple that
carries the main point of that fact.
"""

IDFORM = """Write every identifier in the form of the official RDFS: the code, an
underscore, and the official English name with underscores, exactly as
published (classes begin with E, or I for CRMinf; properties begin with P, or J
for CRMinf; an inverse property has an `i` after its number).
"""

SCHEMA12 = """## Output

Return one JSON object and nothing else, of exactly this shape:

```json
{
  "facts": [
    {
      "id": "F01",
      "statements": [
        {
          "core": true,
          "subject": {"class": "<class identifier>", "is": "<what the subject is, in a few words>"},
          "property": "<property identifier>",
          "object": {"class": "<class identifier>", "is": "<what the object is, in a few words>"}
        },
        {
          "core": false,
          "subject": {"class": "<class identifier>", "is": "<...>"},
          "property": "<property identifier>",
          "object": {"literal": "<text | number | date | term>", "is": "<the value>"}
        }
      ]
    }
  ]
}
```

- `facts` has 29 entries, F01 to F29, in order.
- An object has EITHER `class` (it is a thing with its own identity) OR
  `literal` (it is a plain value: `text`, `number`, `date`, or `term` for a
  word taken from a fixed vocabulary). Never both.
- `is` is free text for a human reader; it is not scored.
"""

COND1 = """## How to type the statements

Type every subject, property and object with **CIDOC-CRM** (the current 7.x
version), and with its **CRMinf** extension where a fact is a claim, a rumour or
a belief rather than something established. No list of classes or properties is
supplied: use the identifiers as you know them.

""" + IDFORM

COND2 = """## How to type the statements

Type every subject, property and object with **CIDOC-CRM** and, where a fact is
a claim, a rumour or a belief rather than something established, its **CRMinf**
extension. The complete list of classes and properties is given at the end of
this text. Use ONLY identifiers from that list, written exactly as listed. Do
not invent a class or a property.
"""

COND3 = """## How to type the statements

The knowledge graph already has a schema: a set of models (kinds of record),
each with fields. The complete field list is given below as CSV. Every field
already carries a CIDOC-CRM class and property.

For each statement:

- **Where an existing field fits, use it.** Give the model and the field.
- **Where none fits, declare a new field** on an existing model (or, if no
  model fits, on a new model). A new field must be typed with a CIDOC-CRM class
  and property, or with the CRMinf extension where the fact is a claim, a
  rumour or a belief rather than something established. The complete list of
  classes and properties is given at the end of this text. Use ONLY identifiers
  from that list for anything new, written exactly as listed. Do not invent a
  class or a property.

New records of an existing model (a new person, a new event, ...) can always be
created; that is not a new field.
"""

SCHEMA3 = """## Output

Return one JSON object and nothing else, of exactly this shape:

```json
{
  "facts": [
    {
      "id": "F01",
      "statements": [
        {
          "core": true,
          "use": "existing",
          "model": "<model name from the field list>",
          "field": "<field name from the field list>",
          "record": "<which record this is set on, in a few words>",
          "value": "<the value or the linked record, in a few words>"
        },
        {
          "core": false,
          "use": "new",
          "model": "<an existing model name, or a new model name>",
          "model_class": "<class identifier of the model; required if the model is new>",
          "field": "<a short name for the new field>",
          "datatype": "<text | number | date | term | link>",
          "property": "<property identifier>",
          "object": {"class": "<class identifier>"},
          "record": "<which record this is set on>",
          "value": "<the value or the linked record>"
        }
      ]
    }
  ]
}
```

- `facts` has 29 entries, F01 to F29, in order.
- A statement is one field set on one record. Use as many or as few statements
  per fact as you judge the fact needs. In each fact mark exactly ONE statement
  `"core": true`: the one that carries the main point of that fact.
- For a new field, `object` is EITHER `{"class": "<class identifier>"}` (the
  value is a thing with its own identity, or a node of that class) OR
  `{"literal": "<text | number | date | term>"}` (a plain value). Never both.
- In the field list, `inside_field` names the group field a field sits inside;
  the classes `E62_String` and `E60_Number` there mean a plain text or number
  value.
- `record` and `value` are free text for a human reader; they are not scored.
"""


def closed_list():
    C, P = O["classes"], O["properties"]

    def key(k):
        import re
        m = re.match(r"([A-Z]+)(\d+)([a-z]*)", k)
        return (m.group(1), int(m.group(2)), m.group(3))
    v = "; ".join(m["versionInfo"] for m in O["meta"])
    out = ["## The complete list of classes and properties", "", f"Source: {v}.", "",
           "### Classes (identifier: label)", ""]
    out += [f"- {k}: {C[k]['label']}" for k in sorted(C, key=key)]
    out += ["", "### Properties (identifier: label)", ""]
    out += [f"- {k}: {P[k]['label']}" for k in sorted(P, key=key)]
    return "\n".join(out) + "\n"


def main():
    os.makedirs(os.path.join(here, "prompts"), exist_ok=True)
    fields = open(os.path.join(here, "cairn_fields.csv")).read()
    c1 = "\n".join([INTRO, COND1, STATEMENT, CAST, FACTS, SCHEMA12])
    c2 = "\n".join([INTRO, COND2, STATEMENT, CAST, FACTS, SCHEMA12, closed_list()])
    c3 = "\n".join([INTRO, COND3, CAST, FACTS, SCHEMA3,
                    "## The existing field list (CSV)\n\n```csv\n" + fields + "```\n", closed_list()])
    for n, t in (("cond1", c1), ("cond2", c2), ("cond3", c3)):
        open(os.path.join(here, "prompts", n + ".md"), "w").write(t)


if __name__ == "__main__":
    main()

# Task

You are recording what was learnt during a tabletop role-playing session into a
knowledge graph. Below are 29 facts, each as one sentence a player heard at the
table. For each fact, write the statement or statements you would store.

Work from this text alone. Do not use any tool, file or other source to look
anything up; nothing else is needed and there is no trick.

## How to type the statements

Type every subject, property and object with **CIDOC-CRM** (the current 7.x
version), and with its **CRMinf** extension where a fact is a claim, a rumour or
a belief rather than something established. No list of classes or properties is
supplied: use the identifiers as you know them.

Write every identifier in the form of the official RDFS: the code, an
underscore, and the official English name with underscores, exactly as
published (classes begin with E, or I for CRMinf; properties begin with P, or J
for CRMinf; an inverse property has an `i` after its number).

A statement is one triple: a subject of some class, one property, and an object
that is either of some class or a plain value. If a fact needs an intermediate
thing (an event, say), give each triple as a statement of its own. Use as many
or as few statements per fact as you judge the fact needs.

In each fact mark exactly ONE statement `"core": true`: the single triple that
carries the main point of that fact.

## Who and what is named

- Hollowmere: a stilt-village in the marsh. The Hollowmere ford: the river crossing beside it.
- The Sunken Chapel: a chapel. Gallow Hill: a hill with a gibbet on it. The Wood: a forest.
- The Long Raft: a great moored barge.
- The Chapter of Ash: a religious order. The Ferrymen: the guild that works the ferries. The Brackenfolk: a marsh clan.
- Brother Alder: the bell-keeper, of the Chapter of Ash. Sister Alda: a different person. Old Marta: a ferrywoman. Hroth the Antlered: war-leader of the Brackenfolk. Dunstan Pike, Old Tam, Nettle: people met or heard of during play.
- Wren Tallow, Corvin Ashby, Isolde Fenn: the three player characters, together 'the party'.
- The Bell of the Drowned: an old bell with strange properties. The Rusted Gibbet Key: a key.
- Dates are written year-month-day in the game world's calendar, e.g. 0431-10-02.

## The facts

- **F01** The Burning of Hollowmere happened on the night of 0431-10-02.
- **F02** Brother Alder is called "the Candle".
- **F03** Sister Alda is a novice of the Chapter of Ash and lives at the Sunken Chapel.
- **F04** Sister Alda says that Hroth the Antlered set the fire at Hollowmere, and that she saw him do it.
- **F05** Old Marta passes on a rumour, which she had from nobody she could name, that a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel.
- **F06** The Ferrymen charge a toll of 3 gold a head at the Hollowmere ford.
- **F07** The party's one torch has been lit three times and is now spent.
- **F08** Wren Tallow now has 2 gold, Corvin Ashby has 4 gold and Isolde Fenn has 13 gold.
- **F09** The Bell of the Drowned rang three times on the night of the Burning of Hollowmere.
- **F10** The Chapter of Ash's knock at the night-door of the Sunken Chapel is two slow, then three quick.
- **F11** The Ferrymen's base is now the Long Raft; it is no longer Hollowmere.
- **F12** The Long Raft lies at map hex D4.
- **F13** Dunstan Pike is a ferry-reeve of the Ferrymen, and the Ferrymen call him "the Reeve".
- **F14** A Brackenfolk prisoner says that the Brackenfolk are sworn enemies of the Chapter of Ash.
- **F15** The prisoner repeats a rumour ("they say") that Hroth the Antlered cannot be killed while he wears the stag skull.
- **F16** The Brackenfolk muster at Gallow Hill on 0431-10-12.
- **F17** Nettle, a marsh-woman, is the party's hired local guide at 5 gold a day, and Corvin Ashby paid her 10 gold for two days.
- **F18** Old Tam, who was reeve before Dunstan Pike, drowned at the Hollowmere ford on 0431-09-20.
- **F19** A raftman passes on a rumour that Dunstan Pike drowned Old Tam.
- **F20** The inscription on the Bell of the Drowned says that the bell is silenced only when it is packed with grave-earth from Gallow Hill.
- **F21** The party did not make camp on the night of 0431-10-10, so each of the three now has one Fatigue and is deprived.
- **F22** Sister Alda confesses that she lied: Hroth was not at Hollowmere, the fire began in the Chapter of Ash's lamp-oil store, and she set it on Brother Alder's order.
- **F23** Old Marta now counts Brother Alder as her enemy.
- **F24** Isolde Fenn carries the Rusted Gibbet Key, which was dug up under the gibbet on Gallow Hill on 0431-10-11.
- **F25** Brother Alder is dead: Hroth the Antlered killed him at the Sunken Chapel on 0431-10-12.
- **F26** Corvin Ashby now holds the Bell of the Drowned, which Hroth the Antlered had taken to Gallow Hill.
- **F27** The Sunken Chapel is burned: its roof was fired in the raid of 0431-10-12.
- **F28** The Brackenfolk and the Chapter of Ash swore a pact as allies at Gallow Hill on 0431-09-28, and Hroth the Antlered broke it on 0431-10-12.
- **F29** Hroth the Antlered is alive; he fled into the Wood at dawn on 0431-10-13.

## Output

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

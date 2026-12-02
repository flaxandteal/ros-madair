"""The cue set of the fact-vector probe. Written and committed BEFORE any cue or pair was embedded.

A pair is written `Model.field=Value` (the field's alias; the concept's preferred label).
  pairs    the pairs that should come back (in the DECLARED candidate set: every concept field
           with every concept of its collection; a pair no record holds can still be right)
  ok       pairs that are defensible and count neither as right nor as wrong
  ext      right pairs that exist only in the short-string EXTENSION (a string field's short
           value, e.g. Place.status=Burned; not a concept, so outside the proposal as stated)
  view     the record corpus the record-level figures are taken on: "base", or the base composed
           with one remembered layer
  records  "holders" = every record of the view holding any pair of `pairs` (+ `ext` in the
           extension run); "all" = every record holding ALL of `pairs`; or nothing
  named    records the cue is about that a reader would want back, by the first 8 characters of
           their id (a base record) or by a word of the name (a remembered one): names, which
           these vectors are not expected to reach; counted separately
  half     A = the floor is chosen on it, B = the floor is tested on it

Classes: P a paraphrase of a category; C two categories at once (the record should hold both);
L needs a remembered layer; S a scene description or a compaction summary; N no right answer.
"""

ALDER, HROTH, MARTA = "bdefdd2d", "694fa547", "cf4cb09a"
BRACKEN, CHAPTER, FERRY = "0db3bf3a", "5d8118db", "a6467b2b"
HOLLOWMERE, GALLOW, CHAPEL, WOOD = "17ddb0f5", "6d311ced", "d924956c", "26a06ff5"
BELL, BURNING = "1a08860a", "80fc51ba"

CUES = [
 # ---- P: paraphrase of one category --------------------------------------------------------
 {"id": "P01", "cue": "who is hostile to us",
  "pairs": ["NPC.tie_kind=Enemy", "PC.tie_kind=Enemy"], "ok": ["NPC.tie_kind=Rival", "PC.tie_kind=Rival"]},
 {"id": "P02", "cue": "people we can count on as friends",
  "pairs": ["NPC.tie_kind=Friend", "PC.tie_kind=Friend", "NPC.tie_kind=Close Friend", "PC.tie_kind=Close Friend"]},
 {"id": "P03", "cue": "towns and villages",
  "pairs": ["Place.kind=Settlement"], "ok": ["Group.form=City", "Group.type=Settlers"]},
 {"id": "P04", "cue": "monks, priests and other holy orders",
  "pairs": ["Group.type=Religious"],
  "ok": ["Group.form=Church", "Group.form=Ecclesiarchy", "Group.form=Order", "Group.form=Brotherhood", "Group.type=Cultists", "Group.type=Pilgrims"]},
 {"id": "P05", "cue": "ordinary folk, peasants and labourers", "pairs": ["Group.type=Commoners"]},
 {"id": "P06", "cue": "a wild people bound by kinship",
  "pairs": ["Group.type=Tribe"], "ok": ["Group.form=Clan", "Group.type=Nomads", "Group.form=Horde"]},
 {"id": "P07", "cue": "things to fight with: swords, axes, bows", "pairs": ["Item Type.kind=Weapon"]},
 {"id": "P08", "cue": "protective gear worn in battle, like helmets and shields",
  "pairs": ["Item Type.kind=Armor"], "ok": ["Item Type.kind=Gear"]},
 {"id": "P09", "cue": "heavy things that are awkward to carry", "pairs": ["Item Type.properties=bulky"]},
 {"id": "P10", "cue": "carts, boats and beasts to ride", "pairs": ["Item Type.kind=Transport"]},
 {"id": "P11", "cue": "the price lists and things you can buy",
  "pairs": ["Rule.category=Marketplace"], "ok": ["Group.form=Market", "Group.type=Merchants", "Item Type.kind=Service"]},
 {"id": "P12", "cue": "how to make a new character", "pairs": ["Rule.category=Character Creation"]},
 {"id": "P13", "cue": "advice for whoever runs the game", "pairs": ["Rule.category=Warden's Guide"]},
 {"id": "P14", "cue": "a wide area of country containing other places", "pairs": ["Place.kind=Region"]},
 {"id": "P15", "cue": "a notable feature of the landscape that travellers steer by",
  "pairs": ["Place.kind=Landmark"], "ok": ["Place.kind=Waypoint"]},
 {"id": "P16", "cue": "paid work done for you by someone else",
  "pairs": ["Item Type.kind=Service"],
  "ok": ["NPC.tie_kind=Employee", "PC.tie_kind=Employee", "NPC.tie_kind=Employer", "PC.tie_kind=Employer"]},
 # ---- C: two categories at once; the right records hold both -------------------------------
 {"id": "C01", "cue": "big weapons that are awkward to carry",
  "pairs": ["Item Type.kind=Weapon", "Item Type.properties=bulky"], "records": "all"},
 {"id": "C02", "cue": "cheap trifling bits of gear",
  "pairs": ["Item Type.kind=Gear", "Item Type.properties=petty"], "records": "all"},
 {"id": "C03", "cue": "bulky armour",
  "pairs": ["Item Type.kind=Armor", "Item Type.properties=bulky"], "records": "all"},
 {"id": "C04", "cue": "slow means of transport",
  "pairs": ["Item Type.kind=Transport", "Item Type.properties=slow"], "records": "all"},
 # ---- L: needs a remembered layer ----------------------------------------------------------
 {"id": "L01", "cue": "run-ins with hostile scouts along the way", "view": "cap-wren",
  "pairs": ["Event.kind=Encounter"], "ok": ["Event.kind=Battle"]},
 {"id": "L02", "cue": "the legs of our travels, from one place to the next", "view": "fields-wren",
  "pairs": ["Event.kind=Journey"], "ok": ["Event.kind=Migration"]},
 {"id": "L03", "cue": "written scraps and jottings we found or kept", "view": "cap-wren",
  "pairs": ["Document.kind=Note"], "ok": ["Document.kind=Letter"]},
 {"id": "L04", "cue": "something that happened by itself, like a fire or a flood, not anyone's doing", "view": "fields-wren",
  "pairs": ["Event.kind=Natural Event"]},
 {"id": "L05", "cue": "who has turned against a former friend", "view": "cap-wren",
  "pairs": ["NPC.tie_kind=Enemy", "PC.tie_kind=Enemy"],
  "ok": ["NPC.tie_kind=Friend", "PC.tie_kind=Friend", "NPC.tie_kind=Rival", "PC.tie_kind=Rival", "NPC.tie_kind=Close Friend", "PC.tie_kind=Close Friend"],
  "named": [MARTA, ALDER]},
 {"id": "L06", "cue": "places that were destroyed by fire", "view": "cap-wren",
  "pairs": [], "ext": ["Place.status=Burned", "Place.status=burned"], "named": [CHAPEL, HOLLOWMERE]},
 {"id": "L07", "cue": "where is the barge tied up", "view": "cap-wren",
  "pairs": [], "ext": ["Place.status=Moored"], "named": ["Long Raft"]},
 {"id": "L08", "cue": "equipment the party carries for a job, such as a torch", "view": "fields-corvin",
  "pairs": ["Item Type.kind=Tool"], "ok": ["Item Type.kind=Gear"]},
 {"id": "L09", "cue": "a spot worth visiting that is neither a town nor a dungeon", "view": "cap-wren",
  "pairs": ["Place.kind=Site"], "ok": ["Place.kind=Curiosity", "Place.kind=Landmark", "Place.kind=Waypoint"]},
 # ---- S: a scene description or a compaction summary ----------------------------------------
 {"id": "S01", "cue": "It is evening. You reach the Sunken Chapel, a half-flooded holy site in the Weeping Wood. The bell-keeper, "
                      "a monk of a religious order, lets you in. Villagers from the burned settlement shelter inside.",
  "pairs": ["Place.kind=Site", "Group.type=Religious", "Place.kind=Settlement"], "ext": ["Place.status=Burned", "Place.status=burned"],
  "ok": ["Group.form=Order", "Group.form=Church", "Group.type=Settlers"],
  "named": [CHAPEL, WOOD, ALDER, CHAPTER, HOLLOWMERE]},
 {"id": "S02", "cue": "At the ford the ferrymen, common river folk, bar your way and demand a toll. Across the water a tribe of "
                      "raiders, their sworn enemies, are gathering.",
  "pairs": ["Group.type=Commoners", "Group.type=Tribe"], "ok": ["NPC.tie_kind=Enemy", "PC.tie_kind=Enemy", "Route.kind=Crossing"],
  "named": [FERRY, BRACKEN]},
 {"id": "S03", "cue": "Summary so far: the party travelled by night to Gallow Hill, a landmark with a gibbet, skirmished with "
                      "Brackenfolk scouts at the ford and took a prisoner, and found a note on a tally stick. Old Marta now "
                      "counts Brother Alder her enemy.", "view": "cap-wren",
  "pairs": ["Event.kind=Journey", "Place.kind=Landmark", "Event.kind=Encounter", "Document.kind=Note", "NPC.tie_kind=Enemy"],
  "ok": ["PC.tie_kind=Enemy", "Event.kind=Battle"],
  "named": [GALLOW, BRACKEN, MARTA, ALDER]},
 {"id": "S04", "cue": "The trader lays out his wares: a few blades and a bow, a mail shirt, rope and lanterns, and a mule and "
                      "cart for hire.",
  "pairs": ["Item Type.kind=Weapon", "Item Type.kind=Armor", "Item Type.kind=Gear", "Item Type.kind=Transport"],
  "ok": ["Item Type.kind=Service", "Item Type.kind=Tool", "Group.type=Merchants", "Rule.category=Marketplace", "Group.form=Market"]},
 {"id": "S05", "cue": "Recap: Hollowmere, the stilt-village, burned on the night of 0431-10-02. The Chapter of Ash, the monks of "
                      "the chapel, were blamed by the Ferrymen. The Brackenfolk tribe hold Gallow Hill.",
  "pairs": ["Place.kind=Settlement", "Group.type=Religious", "Group.type=Tribe"], "ext": ["Place.status=Burned", "Place.status=burned"],
  "ok": ["Place.kind=Landmark", "Event.kind=Natural Event", "Group.form=Order", "Group.form=Church"],
  "named": [HOLLOWMERE, CHAPTER, FERRY, BRACKEN, GALLOW, BURNING]},
 {"id": "S06", "cue": "A relic changes hands: the old bell is taken from its keeper and carried off by the tribe's war-leader.",
  "pairs": ["Event.kind=Transfer of Custody", "Group.type=Tribe"], "ok": ["Item Type.kind=Relic"],
  "named": [BELL, HROTH, ALDER, BRACKEN]},
 {"id": "S07", "cue": "Wren, Corvin and Isolde hold 2, 4 and 13 gold. Corvin carries the Bell of the Drowned; Isolde has the Rusted "
                      "Gibbet Key. The muster at Gallow Hill is on 0431-10-12. The Long Raft lies at hex D4.", "view": "cap-wren",
  "pairs": [], "ext": ["Place.hex=D4"], "named": [BELL, GALLOW, "Long Raft", "Gibbet Key"]},
 {"id": "S08", "cue": "Old Tam drowned at the Hollowmere ford on 0431-09-20; some say Dunstan Pike, the new Reeve, pushed him. "
                      "Nettle was hired as a guide for 10 gold.", "view": "cap-wren",
  "pairs": ["Event.kind=Death"],
  "ok": ["NPC.tie_kind=Employee", "PC.tie_kind=Employee", "NPC.tie_kind=Employer", "PC.tie_kind=Employer"],
  "named": ["Old Tam", "Pike", "Nettle"]},
 {"id": "S09", "cue": "A quiet settlement of artisans and merchants; the nobles keep to the hill and the guild runs the market.",
  "pairs": ["Place.kind=Settlement", "Group.type=Artisans", "Group.type=Merchants", "Group.type=Nobles", "Group.form=Guild", "Group.form=Market"],
  "ok": ["Group.type=Settlers", "Rule.category=Marketplace"]},
 {"id": "S10", "cue": "A towering, scarred sellsword with a gravelly voice and filthy clothes, vain and greedy.",
  "pairs": ["PC.physique=Towering", "PC.skin=Scarred", "PC.speech=Gravelly", "PC.clothing=Filthy", "PC.vice=Vain", "PC.vice=Greedy"],
  "ok": ["PC.hair=Filthy", "PC.scar_kind=Lasting Scar"]},
 # ---- N: no right answer; the right result is "nothing close" -------------------------------
 {"id": "N01", "cue": "what is the weather forecast for tomorrow", "pairs": []},
 {"id": "N02", "cue": "how many hit points does the troll have", "pairs": []},
 {"id": "N03", "cue": "the colour of the banner over the gate", "pairs": []},
 {"id": "N04", "cue": "quarterly revenue of the software division", "pairs": []},
 {"id": "N05", "cue": "what did Sister Alda confess", "pairs": []},
 {"id": "N06", "cue": "how much gold does Corvin have left", "pairs": []},
 {"id": "N07", "cue": "a recipe for sourdough bread", "pairs": []},
 {"id": "N08", "cue": "the date of the muster at Gallow Hill", "pairs": [], "named": [GALLOW]},
 {"id": "N09", "cue": "who holds the bell now", "pairs": [], "named": [BELL]},
 {"id": "N10", "cue": "perspex sheeting and other plastics", "pairs": []},
 {"id": "N11", "cue": "the wizard's favourite constellation", "pairs": []},
 {"id": "N12", "cue": "Hroth the Antlered", "pairs": [], "named": [HROTH]},
 {"id": "N13", "cue": "football league standings", "pairs": []},     # a trap: Group.form=League shares a word
 {"id": "N14", "cue": "the knock that opens the night-door", "pairs": []},
]

# The halves alternate within each class, in the order written.
_n = {}
for c in CUES:
    k = c["id"][0]
    c["class"] = k
    c["half"] = "AB"[_n.get(k, 0) % 2]
    _n[k] = _n.get(k, 0) + 1
    c.setdefault("ok", []); c.setdefault("ext", []); c.setdefault("view", "base"); c.setdefault("named", [])
    c.setdefault("records", "holders" if c["pairs"] or c["ext"] else None)

if __name__ == "__main__":
    import collections
    print(len(CUES), collections.Counter((c["class"], c["half"]) for c in CUES))
    print("no right concept pair:", sum(not c["pairs"] for c in CUES))

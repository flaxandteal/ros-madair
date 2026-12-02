# Task

You are recording what was learnt during a tabletop role-playing session into a
knowledge graph. Below are 29 facts, each as one sentence a player heard at the
table. For each fact, write the statement or statements you would store.

Work from this text alone. Do not use any tool, file or other source to look
anything up; nothing else is needed and there is no trick.

## How to type the statements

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

## The existing field list (CSV)

```csv
model,model_class,field,inside_field,label,datatype,class,property,links_to
Place,E53_Place,name,,Name,string,E41_Appellation,P1_is_identified_by,
Place,E53_Place,description,,Description,string,E62_String,P3_has_note,
Place,E53_Place,kind,,Kind,concept,E55_Type,P2_has_type,Place Kind
Place,E53_Place,status,,Status,string,E62_String,P3_has_note,
Place,E53_Place,hex,,Hex,string,E41_Appellation,P1_is_identified_by,
Place,E53_Place,within,,Within,resource-instance-list,E53_Place,P89_falls_within,place
Place,E53_Place,terrain,,Terrain,concept,E55_Type,P2_has_type,Terrain Difficulty
Place,E53_Place,geometry,,Geometry,geojson-feature-collection,E94_Space_Primitive,P168_place_is_defined_by,
Route,E53_Place,name,,Name,string,E41_Appellation,P1_is_identified_by,
Route,E53_Place,description,,Description,string,E62_String,P3_has_note,
Route,E53_Place,kind,,Kind,concept,E55_Type,P2_has_type,Route Kind
Route,E53_Place,connects,,Connects,resource-instance-list,E53_Place,cairn:connects,place
Route,E53_Place,hazards,,Hazards,resource-instance-list,E18_Physical_Thing,P53i_is_former_or_current_location_of,creature
Route,E53_Place,distance,,Distance,concept,E55_Type,P2_has_type,Path Distance
Route,E53_Place,terrain,,Terrain,concept,E55_Type,P2_has_type,Terrain Difficulty
Route,E53_Place,watches,,Watches,number,E60_Number,P3_has_note,
Group,E74_Group,name,,Name,string,E41_Appellation,P1_is_identified_by,
Group,E74_Group,description,,Description,string,E62_String,P3_has_note,
Group,E74_Group,type,,Type,concept-list,E55_Type,P2_has_type,Group Type
Group,E74_Group,form,,Form,concept,E55_Type,P2_has_type,Group Form
Group,E74_Group,role,,Role,concept-list,E55_Type,P2_has_type,Group Role
Group,E74_Group,disposition,,Disposition,concept,E55_Type,P2_has_type,Disposition
Group,E74_Group,base,,Base,resource-instance-list,E53_Place,P74_has_current_or_former_residence,place
Group,E74_Group,allies,,Allies,resource-instance-list,E74_Group,cairn:allied_with,group
Group,E74_Group,enemies,,Enemies,resource-instance-list,E74_Group,cairn:hostile_to,group
Group,E74_Group,member_of,,Member of,resource-instance-list,E74_Group,P107i_is_current_or_former_member_of,group
NPC,E21_Person,name,,Name,string,E41_Appellation,P1_is_identified_by,
NPC,E21_Person,description,,Description,string,E62_String,P3_has_note,
NPC,E21_Person,hp,,HP,number,E54_Dimension,P43_has_dimension,
NPC,E21_Person,str,,STR,number,E54_Dimension,P43_has_dimension,
NPC,E21_Person,dex,,DEX,number,E54_Dimension,P43_has_dimension,
NPC,E21_Person,wil,,WIL,number,E54_Dimension,P43_has_dimension,
NPC,E21_Person,armor,,Armor,number,E54_Dimension,P43_has_dimension,
NPC,E21_Person,member_of,,Member of,resource-instance-list,E74_Group,P107i_is_current_or_former_member_of,group
NPC,E21_Person,home,,Home,resource-instance-list,E53_Place,P74_has_current_or_former_residence,place
NPC,E21_Person,background,,Background,resource-instance-list,E55_Type,P2_has_type,background
NPC,E21_Person,statblock,,Stat block,resource-instance-list,E55_Type,P2_has_type,monstertype
NPC,E21_Person,ties,,Ties,semantic,E13_Attribute_Assignment,P140i_was_attributed_by,
NPC,E21_Person,tie_with,ties,With,resource-instance,E21_Person,P141_assigned,npc|pc
NPC,E21_Person,tie_kind,ties,Kind,concept,E55_Type,P177_assigned_property_of_type,Tie Kind
Creature,E20_Biological_Object,name,,Name,string,E41_Appellation,P1_is_identified_by,
Creature,E20_Biological_Object,description,,Description,string,E62_String,P3_has_note,
Creature,E20_Biological_Object,type,,Type,resource-instance-list,E55_Type,P2_has_type,monstertype
Creature,E20_Biological_Object,hp,,Current HP,number,E54_Dimension,P43_has_dimension,
Creature,E20_Biological_Object,location,,Location,resource-instance-list,E53_Place,P55_has_current_location,place
Relic,E22_Human-Made_Object,name,,Name,string,E41_Appellation,P1_is_identified_by,
Relic,E22_Human-Made_Object,description,,Description,string,E62_String,P3_has_note,
Relic,E22_Human-Made_Object,itemtype,,Item type,resource-instance-list,E55_Type,P2_has_type,itemtype
Relic,E22_Human-Made_Object,location,,Location,resource-instance-list,E53_Place,P55_has_current_location,place
Relic,E22_Human-Made_Object,holder,,Holder,resource-instance-list,E39_Actor,P52_has_current_owner,npc|group|pc
Relic,E22_Human-Made_Object,carries,,Carries,resource-instance-list,E31_Document,P128_carries,document
Event,E5_Event,name,,Name,string,E41_Appellation,P1_is_identified_by,
Event,E5_Event,kind,,Kind,concept,E55_Type,P2_has_type,Event Kind
Event,E5_Event,description,,Description,string,E62_String,P3_has_note,
Event,E5_Event,session,,Session,number,E52_Time-Span,P4_has_time-span,
Event,E5_Event,when,,When,string,E52_Time-Span,P4_has_time-span,
Event,E5_Event,date,,Date,edtf,E52_Time-Span,P4_has_time-span,
Event,E5_Event,after,,After,resource-instance-list,E2_Temporal_Entity,P183i_starts_after_the_end_of,event
Event,E5_Event,place,,Place,resource-instance-list,E53_Place,P7_took_place_at,place
Event,E5_Event,participants,,Participants,resource-instance-list,E39_Actor,P11_had_participant,npc|group|pc
Event,E5_Event,involved,,Involved,resource-instance-list,E77_Persistent_Item,P12_occurred_in_the_presence_of,relic|document|creature
Rule,E89_Propositional_Object,name,,Name,string,E41_Appellation,P1_is_identified_by,
Rule,E89_Propositional_Object,description,,Text,string,E62_String,P3_has_note,
Rule,E89_Propositional_Object,category,,Category,concept,E55_Type,P2_has_type,Rule Category
Rule,E89_Propositional_Object,section,,Section,number,E60_Number,P3_has_note,
Rule,E89_Propositional_Object,part_of,,Part of,resource-instance-list,E89_Propositional_Object,P148i_is_component_of,rule
Rule,E89_Propositional_Object,refers_to,,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Rule,E89_Propositional_Object,source,,Source,string,E62_String,P3_has_note,
Roll Table,E89_Propositional_Object,name,,Name,string,E41_Appellation,P1_is_identified_by,
Roll Table,E89_Propositional_Object,description,,Description,string,E62_String,P3_has_note,
Roll Table,E89_Propositional_Object,die,,Die,string,E62_String,P3_has_note,
Roll Table,E89_Propositional_Object,columns,,Columns,string,E62_String,P3_has_note,
Roll Table,E89_Propositional_Object,entries,,Entries,string,E62_String,P3_has_note,
Roll Table,E89_Propositional_Object,section,,Section,number,E60_Number,P3_has_note,
Roll Table,E89_Propositional_Object,part_of,,Part of,resource-instance-list,E89_Propositional_Object,P148i_is_component_of,rule
Roll Table,E89_Propositional_Object,about,,About,resource-instance-list,E1_CRM_Entity,P129_is_about,background|campaign
Roll Table,E89_Propositional_Object,refers_to,,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Roll Table,E89_Propositional_Object,source,,Source,string,E62_String,P3_has_note,
Background,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Background,E55_Type,description,,Description,string,E62_String,P3_has_note,
Background,E55_Type,names,,Names,string,E62_String,P3_has_note,
Background,E55_Type,gear,,Starting gear (as written),string,E62_String,P3_has_note,
Background,E55_Type,starting_gear,,Starting gear,resource-instance-list,E55_Type,cairn:starts_with,itemtype|spellbook
Background,E55_Type,roll,,Roll,number,E60_Number,P3_has_note,
Background,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule|rolltable
Background,E55_Type,text_refs,,Refers to,semantic,E33_Linguistic_Object,P67i_is_referred_to_by,
Background,E55_Type,refers_to,text_refs,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Background,E55_Type,source,,Source,string,E62_String,P3_has_note,
Monster Type,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Monster Type,E55_Type,description,,Description,string,E62_String,P3_has_note,
Monster Type,E55_Type,hp,,HP,number,E54_Dimension,P43_has_dimension,
Monster Type,E55_Type,armor,,Armor,number,E54_Dimension,P43_has_dimension,
Monster Type,E55_Type,str,,STR,number,E54_Dimension,P43_has_dimension,
Monster Type,E55_Type,dex,,DEX,number,E54_Dimension,P43_has_dimension,
Monster Type,E55_Type,wil,,WIL,number,E54_Dimension,P43_has_dimension,
Monster Type,E55_Type,attacks,,Attacks,string,E62_String,P3_has_note,
Monster Type,E55_Type,group,,Group,resource-instance-list,E55_Type,P127_has_broader_term,monstergroup
Monster Type,E55_Type,spells,,Spells,resource-instance-list,E55_Type,cairn:wields,spellbook
Monster Type,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule|rolltable
Monster Type,E55_Type,text_refs,,Refers to,semantic,E33_Linguistic_Object,P67i_is_referred_to_by,
Monster Type,E55_Type,refers_to,text_refs,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Monster Type,E55_Type,source,,Source,string,E62_String,P3_has_note,
Monster Group,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Monster Group,E55_Type,description,,Description,string,E62_String,P3_has_note,
Monster Group,E55_Type,roll,,Roll,number,E60_Number,P3_has_note,
Monster Group,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule|rolltable
Monster Group,E55_Type,source,,Source,string,E62_String,P3_has_note,
Item Type,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Item Type,E55_Type,description,,Description,string,E62_String,P3_has_note,
Item Type,E55_Type,kind,,Kind,concept,E55_Type,P2_has_type,Item Kind
Item Type,E55_Type,damage,,Damage,string,E62_String,P3_has_note,
Item Type,E55_Type,armor,,Armor,number,E54_Dimension,P43_has_dimension,
Item Type,E55_Type,slots,,Slots,number,E54_Dimension,P43_has_dimension,
Item Type,E55_Type,uses,,Uses,number,E54_Dimension,P43_has_dimension,
Item Type,E55_Type,charges,,Charges,number,E54_Dimension,P43_has_dimension,
Item Type,E55_Type,properties,,Properties,concept-list,E55_Type,P2_has_type,Item Property
Item Type,E55_Type,recharge,,Recharge,string,E62_String,P3_has_note,
Item Type,E55_Type,price,,Price (gp),number,E54_Dimension,P43_has_dimension,
Item Type,E55_Type,spell,,Spell,resource-instance-list,E55_Type,cairn:holds_spell,spellbook
Item Type,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule|rolltable
Item Type,E55_Type,text_refs,,Refers to,semantic,E33_Linguistic_Object,P67i_is_referred_to_by,
Item Type,E55_Type,refers_to,text_refs,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Item Type,E55_Type,source,,Source,string,E62_String,P3_has_note,
Spellbook,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Spellbook,E55_Type,description,,Effect,string,E62_String,P3_has_note,
Spellbook,E55_Type,quirk,,Quirk,string,E62_String,P3_has_note,
Spellbook,E55_Type,roll,,Roll,number,E60_Number,P3_has_note,
Spellbook,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule|rolltable
Spellbook,E55_Type,text_refs,,Refers to,semantic,E33_Linguistic_Object,P67i_is_referred_to_by,
Spellbook,E55_Type,refers_to,text_refs,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,rule|rolltable|itemtype|spellbook|monstertype|monstergroup|background|hireling
Spellbook,E55_Type,source,,Source,string,E62_String,P3_has_note,
Hireling Role,E55_Type,name,,Name,string,E41_Appellation,P1_is_identified_by,
Hireling Role,E55_Type,description,,Description,string,E62_String,P3_has_note,
Hireling Role,E55_Type,wage,,Wage (gp/day),number,E54_Dimension,P43_has_dimension,
Hireling Role,E55_Type,listed_in,,Listed in,resource-instance-list,E89_Propositional_Object,P67i_is_referred_to_by,rule
Hireling Role,E55_Type,source,,Source,string,E62_String,P3_has_note,
Universe,E89_Propositional_Object,name,,Name,string,E41_Appellation,P1_is_identified_by,
Universe,E89_Propositional_Object,description,,Description,string,E62_String,P3_has_note,
Universe,E89_Propositional_Object,published,,Published,boolean,E62_String,P3_has_note,
Era,E4_Period,name,,Name,string,E41_Appellation,P1_is_identified_by,
Era,E4_Period,description,,Description,string,E62_String,P3_has_note,
Era,E4_Period,universe,,Universe,resource-instance-list,E89_Propositional_Object,cairn:period_of,universe
Era,E4_Period,when,,When,string,E62_String,P3_has_note,
Era,E4_Period,dates,,Dates,edtf,E52_Time-Span,P4_has_time-span,
Era,E4_Period,sequence,,Order,number,E60_Number,P3_has_note,
Era,E4_Period,published,,Published,boolean,E62_String,P3_has_note,
Campaign,E7_Activity,name,,Name,string,E41_Appellation,P1_is_identified_by,
Campaign,E7_Activity,description,,Description,string,E62_String,P3_has_note,
Campaign,E7_Activity,universes,,Set in,resource-instance-list,E1_CRM_Entity,cairn:set_in,universe|era
Campaign,E7_Activity,dates,,Dates,edtf,E52_Time-Span,P4_has_time-span,
Campaign,E7_Activity,published,,Published,boolean,E62_String,P3_has_note,
PC,E21_Person,name,,Name,string,E41_Appellation,P1_is_identified_by,
PC,E21_Person,player,,Player,string,E62_String,cairn:played_by,
PC,E21_Person,description,,Description,string,E62_String,P3_has_note,
PC,E21_Person,member_of,,Member of,resource-instance-list,E74_Group,P107i_is_current_or_former_member_of,group
PC,E21_Person,home,,Home,resource-instance-list,E53_Place,P74_has_current_or_former_residence,place
PC,E21_Person,background,,Background,resource-instance-list,E55_Type,P2_has_type,background
PC,E21_Person,age,,Age,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,str,,STR,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,dex,,DEX,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,wil,,WIL,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,str_max,,Max STR,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,dex_max,,Max DEX,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,wil_max,,Max WIL,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,hp,,HP,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,hp_max,,Max HP,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,armor,,Armor,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,gold,,Gold (gp),number,E54_Dimension,P43_has_dimension,
PC,E21_Person,fatigue,,Fatigue,number,E54_Dimension,P43_has_dimension,
PC,E21_Person,deprived,,Deprived,boolean,E62_String,P3_has_note,
PC,E21_Person,physique,,Physique,concept,E55_Type,P2_has_type,Physique
PC,E21_Person,skin,,Skin,concept,E55_Type,P2_has_type,Skin
PC,E21_Person,hair,,Hair,concept,E55_Type,P2_has_type,Hair
PC,E21_Person,face,,Face,concept,E55_Type,P2_has_type,Face
PC,E21_Person,speech,,Speech,concept,E55_Type,P2_has_type,Speech
PC,E21_Person,clothing,,Clothing,concept,E55_Type,P2_has_type,Clothing
PC,E21_Person,virtue,,Virtue,concept,E55_Type,P2_has_type,Virtue
PC,E21_Person,vice,,Vice,concept,E55_Type,P2_has_type,Vice
PC,E21_Person,bond,,Bond,string,E62_String,P3_has_note,
PC,E21_Person,omen,,Omen,string,E62_String,P3_has_note,
PC,E21_Person,inventory,,Inventory,resource-instance-list,E55_Type,cairn:carries,itemtype|spellbook
PC,E21_Person,scars,,Scars,semantic,E3_Condition_State,P44_has_condition,
PC,E21_Person,scar_kind,scars,Scar,concept,E55_Type,P2_has_type,Scar
PC,E21_Person,scar_note,scars,Note,string,E62_String,P3_has_note,
PC,E21_Person,ties,,Ties,semantic,E13_Attribute_Assignment,P140i_was_attributed_by,
PC,E21_Person,tie_with,ties,With,resource-instance,E21_Person,P141_assigned,npc|pc
PC,E21_Person,tie_kind,ties,Kind,concept,E55_Type,P177_assigned_property_of_type,Tie Kind
Document,E31_Document,name,,Name,string,E41_Appellation,P1_is_identified_by,
Document,E31_Document,description,,Content,string,E62_String,P3_has_note,
Document,E31_Document,kind,,Kind,concept,E55_Type,P2_has_type,Document Kind
Document,E31_Document,created,,Creation,semantic,E65_Creation,P94i_was_created_by,
Document,E31_Document,created_by,created,Created by,resource-instance-list,E39_Actor,P14_carried_out_by,npc|pc|group
Document,E31_Document,created_when,created,When,string,E52_Time-Span,P4_has_time-span,
Document,E31_Document,refers_to,,Refers to,resource-instance-list,E1_CRM_Entity,P67_refers_to,place|route|relic|itemtype|npc|pc|group|creature|event|document|monstertype|spellbook
Session,E7_Activity,name,,Name,string,E41_Appellation,P1_is_identified_by,
Session,E7_Activity,number,,Session,number,E52_Time-Span,P4_has_time-span,
Session,E7_Activity,played_on,,Played on,string,E52_Time-Span,P4_has_time-span,
Session,E7_Activity,description,,Recap,string,E62_String,P3_has_note,
Session,E7_Activity,campaign,,Part of,resource-instance-list,E7_Activity,P9i_forms_part_of,campaign
Session,E7_Activity,continues,,Continues,resource-instance-list,E7_Activity,P134_continued,session
Session,E7_Activity,characters,,Characters played,resource-instance-list,E21_Person,P11_had_participant,pc
Session,E7_Activity,events,,Played out,resource-instance-list,E5_Event,cairn:played_out,event
Session,E7_Activity,left_off,,Where it ended,string,E62_String,P3_has_note,
Session,E7_Activity,threads,,For next time,string,E62_String,P3_has_note,
```

## The complete list of classes and properties

Source: RDFs Implementation (February 2024) of CIDOC-CRM 7.1.3; CRMinf 1.0 (DRAFT) (October, 2023) including references to CIDOC-CRM 7.1.2, CRMarchaeo 2.0, CRMsci 2.0.

### Classes (identifier: label)

- E1_CRM_Entity: CRM Entity
- E2_Temporal_Entity: Temporal Entity
- E3_Condition_State: Condition State
- E4_Period: Period
- E5_Event: Event
- E6_Destruction: Destruction
- E7_Activity: Activity
- E8_Acquisition: Acquisition
- E9_Move: Move
- E10_Transfer_of_Custody: Transfer of Custody
- E11_Modification: Modification
- E12_Production: Production
- E13_Attribute_Assignment: Attribute Assignment
- E14_Condition_Assessment: Condition Assessment
- E15_Identifier_Assignment: Identifier Assignment
- E16_Measurement: Measurement
- E17_Type_Assignment: Type Assignment
- E18_Physical_Thing: Physical Thing
- E19_Physical_Object: Physical Object
- E20_Biological_Object: Biological Object
- E21_Person: Person
- E22_Human-Made_Object: Human-Made Object
- E24_Physical_Human-Made_Thing: Physical Human-Made Thing
- E25_Human-Made_Feature: Human-Made Feature
- E26_Physical_Feature: Physical Feature
- E27_Site: Site
- E28_Conceptual_Object: Conceptual Object
- E29_Design_or_Procedure: Design or Procedure
- E30_Right: Right
- E31_Document: Document
- E32_Authority_Document: Authority Document
- E33_E41_Linguistic_Appellation: Linguistic Appellation
- E33_Linguistic_Object: Linguistic Object
- E34_Inscription: Inscription
- E35_Title: Title
- E36_Visual_Item: Visual Item
- E37_Mark: Mark
- E39_Actor: Actor
- E41_Appellation: Appellation
- E42_Identifier: Identifier
- E52_Time-Span: Time-Span
- E53_Place: Place
- E54_Dimension: Dimension
- E55_Type: Type
- E56_Language: Language
- E57_Material: Material
- E58_Measurement_Unit: Measurement Unit
- E63_Beginning_of_Existence: Beginning of Existence
- E64_End_of_Existence: End of Existence
- E65_Creation: Creation
- E66_Formation: Formation
- E67_Birth: Birth
- E68_Dissolution: Dissolution
- E69_Death: Death
- E70_Thing: Thing
- E71_Human-Made_Thing: Human-Made Thing
- E72_Legal_Object: Legal Object
- E73_Information_Object: Information Object
- E74_Group: Group
- E77_Persistent_Item: Persistent Item
- E78_Curated_Holding: Curated Holding
- E79_Part_Addition: Part Addition
- E80_Part_Removal: Part Removal
- E81_Transformation: Transformation
- E83_Type_Creation: Type Creation
- E85_Joining: Joining
- E86_Leaving: Leaving
- E87_Curation_Activity: Curation Activity
- E89_Propositional_Object: Propositional Object
- E90_Symbolic_Object: Symbolic Object
- E92_Spacetime_Volume: Spacetime Volume
- E93_Presence: Presence
- E96_Purchase: Purchase
- E97_Monetary_Amount: Monetary Amount
- E98_Currency: Currency
- E99_Product_Type: Product Type
- I1_Argumentation: Argumentation
- I2_Belief: Belief
- I3_Inference_Logic: Inference Logic
- I4_Proposition_Set: Proposition Set
- I5_Inference_Making: Inference Making
- I7_Belief_Adoption: Belief Adoption
- I10_Provenance_Statement: Provenance Statement
- I11_Situation: Situation
- I12_Adopted_Belief: Adopted Belief
- I13_Intended_Meaning_Belief: Intended Meaning Belief
- I14_Provenance_Belief: Provenance Belief
- I15_Provenance_Assessment: Provenance Assessment
- I16_Meaning_Comprehension: Meaning Comprehension
- I17_Categorical_Hypothesis_Building: Categorical Hypothesis Building

### Properties (identifier: label)

- J1_used_as_premise: used as premise
- J1i_was_premise_for: was premise for
- J2_concluded_that: concluded that
- J2i_was_concluded_by: was concluded by
- J3_applied: applied
- J3i_was_applied_by: was applied by
- J4_that: that
- J4i_is_subject_of: is subject of
- J5_holds_to_be: holds to be
- J7_is_based_on_evidence_from: is based on evidence from
- J7i_is_evidence_for: is evidence for
- J13_adopted_interpretation: adopted interpretation
- J13i_was_concluded_by: was concluded by
- J14_adopted_interpretation_of: adopted interpretation of
- J14i_has_adopted_interpretation: has adopted interpretation
- J15_assumed_meaning: assumed meaning
- J15i_was_assumed_by: was assumed by
- J16_assumed_meaning: assumed meaning
- J16i_is_supposed_meaning_in: is supposed meaning in
- J17_about: about
- J17i_has_interpretation: has interpretation
- J18_assumed_provenance: assumed provenance
- J18i_was_assumed_by: was assumed by
- J19_that: that
- J19i_is_subject_of: is subject of
- J20_is_about_the_provenance_of: is about the provenance of
- J20i_has_provenance_claim: has provenance claim
- J21_concluded_provenance: concluded provenance
- J21i_was_assessed_by: was assessed by
- J22_interpreted_meaning_of: interpreted meaning of
- J22i_was_interpreted_by: was interpreted by
- J23_interpreted_meaning_as: interpreted meaning as
- J23i_was_interpretation_by: was interpretation by
- P1_is_identified_by: is identified by
- P1i_identifies: identifies
- P2_has_type: has type
- P2i_is_type_of: is type of
- P3_has_note: has note
- P4_has_time-span: has time-span
- P4i_is_time-span_of: is time-span of
- P5_consists_of: consists of
- P5i_forms_part_of: forms part of
- P7_took_place_at: took place at
- P7i_witnessed: witnessed
- P8_took_place_on_or_within: took place on or within
- P8i_witnessed: witnessed
- P9_consists_of: consists of
- P9i_forms_part_of: forms part of
- P10_falls_within: falls within
- P10i_contains: contains
- P11_had_participant: had participant
- P11i_participated_in: participated in
- P12_occurred_in_the_presence_of: occurred in the presence of
- P12i_was_present_at: was present at
- P13_destroyed: destroyed
- P13i_was_destroyed_by: was destroyed by
- P14_carried_out_by: carried out by
- P14i_performed: performed
- P15_was_influenced_by: was influenced by
- P15i_influenced: influenced
- P16_used_specific_object: used specific object
- P16i_was_used_for: was used for
- P17_was_motivated_by: was motivated by
- P17i_motivated: motivated
- P19_was_intended_use_of: was intended use of
- P19i_was_made_for: was made for
- P20_had_specific_purpose: had specific purpose
- P20i_was_purpose_of: was purpose of
- P21_had_general_purpose: had general purpose
- P21i_was_purpose_of: was purpose of
- P22_transferred_title_to: transferred title to
- P22i_acquired_title_through: acquired title through
- P23_transferred_title_from: transferred title from
- P23i_surrendered_title_through: surrendered title through
- P24_transferred_title_of: transferred title of
- P24i_changed_ownership_through: changed ownership through
- P25_moved: moved
- P25i_moved_by: moved by
- P26_moved_to: moved to
- P26i_was_destination_of: was destination of
- P27_moved_from: moved from
- P27i_was_origin_of: was origin of
- P28_custody_surrendered_by: custody surrendered by
- P28i_surrendered_custody_through: surrendered custody through
- P29_custody_received_by: custody received by
- P29i_received_custody_through: received custody through
- P30_transferred_custody_of: transferred custody of
- P30i_custody_transferred_through: custody transferred through
- P31_has_modified: has modified
- P31i_was_modified_by: was modified by
- P32_used_general_technique: used general technique
- P32i_was_technique_of: was technique of
- P33_used_specific_technique: used specific technique
- P33i_was_used_by: was used by
- P34_concerned: concerned
- P34i_was_assessed_by: was assessed by
- P35_has_identified: has identified
- P35i_was_identified_by: was identified by
- P37_assigned: assigned
- P37i_was_assigned_by: was assigned by
- P38_deassigned: deassigned
- P38i_was_deassigned_by: was deassigned by
- P39_measured: measured
- P39i_was_measured_by: was measured by
- P40_observed_dimension: observed dimension
- P40i_was_observed_in: was observed in
- P41_classified: classified
- P41i_was_classified_by: was classified by
- P42_assigned: assigned
- P42i_was_assigned_by: was assigned by
- P43_has_dimension: has dimension
- P43i_is_dimension_of: is dimension of
- P44_has_condition: has condition
- P44i_is_condition_of: is condition of
- P45_consists_of: consists of
- P45i_is_incorporated_in: is incorporated in
- P46_is_composed_of: is composed of
- P46i_forms_part_of: forms part of
- P48_has_preferred_identifier: has preferred identifier
- P48i_is_preferred_identifier_of: is preferred identifier of
- P49_has_former_or_current_keeper: has former or current keeper
- P49i_is_former_or_current_keeper_of: is former or current keeper of
- P50_has_current_keeper: has current keeper
- P50i_is_current_keeper_of: is current keeper of
- P51_has_former_or_current_owner: has former or current owner
- P51i_is_former_or_current_owner_of: is former or current owner of
- P52_has_current_owner: has current owner
- P52i_is_current_owner_of: is current owner of
- P53_has_former_or_current_location: has former or current location
- P53i_is_former_or_current_location_of: is former or current location of
- P54_has_current_permanent_location: has current permanent location
- P54i_is_current_permanent_location_of: is current permanent location of
- P55_has_current_location: has current location
- P55i_currently_holds: currently holds
- P56_bears_feature: bears feature
- P56i_is_found_on: is found on
- P57_has_number_of_parts: has number of parts
- P59_has_section: has section
- P59i_is_located_on_or_within: is located on or within
- P62_depicts: depicts
- P62i_is_depicted_by: is depicted by
- P65_shows_visual_item: shows visual item
- P65i_is_shown_by: is shown by
- P67_refers_to: refers to
- P67i_is_referred_to_by: is referred to by
- P68_foresees_use_of: foresees use of
- P68i_use_foreseen_by: use foreseen by
- P69_has_association_with: has association with
- P69i_is_associated_with: is associated with
- P70_documents: documents
- P70i_is_documented_in: is documented in
- P71_lists: lists
- P71i_is_listed_in: is listed in
- P72_has_language: has language
- P72i_is_language_of: is language of
- P73_has_translation: has translation
- P73i_is_translation_of: is translation of
- P74_has_current_or_former_residence: has current or former residence
- P74i_is_current_or_former_residence_of: is current or former residence of
- P75_possesses: possesses
- P75i_is_possessed_by: is possessed by
- P76_has_contact_point: has contact point
- P76i_provides_access_to: provides access to
- P79_beginning_is_qualified_by: beginning is qualified by
- P80_end_is_qualified_by: end is qualified by
- P81_ongoing_throughout: ongoing throughout
- P81a_end_of_the_begin: end of the begin
- P81b_begin_of_the_end: begin of the end
- P82_at_some_time_within: at some time within
- P82a_begin_of_the_begin: begin of the begin
- P82b_end_of_the_end: end of the end
- P86_falls_within: falls within
- P86i_contains: contains
- P89_falls_within: falls within
- P89i_contains: contains
- P90_has_value: has value
- P90a_has_lower_value_limit: has lower value limit
- P90b_has_upper_value_limit: has upper value limit
- P91_has_unit: has unit
- P91i_is_unit_of: is unit of
- P92_brought_into_existence: brought into existence
- P92i_was_brought_into_existence_by: was brought into existence by
- P93_took_out_of_existence: took out of existence
- P93i_was_taken_out_of_existence_by: was taken out of existence by
- P94_has_created: has created
- P94i_was_created_by: was created by
- P95_has_formed: has formed
- P95i_was_formed_by: was formed by
- P96_by_mother: by mother
- P96i_gave_birth: gave birth
- P97_from_father: from father
- P97i_was_father_for: was father for
- P98_brought_into_life: brought into life
- P98i_was_born: was born
- P99_dissolved: dissolved
- P99i_was_dissolved_by: was dissolved by
- P100_was_death_of: was death of
- P100i_died_in: died in
- P101_had_as_general_use: had as general use
- P101i_was_use_of: was use of
- P102_has_title: has title
- P102i_is_title_of: is title of
- P103_was_intended_for: was intended for
- P103i_was_intention_of: was intention of
- P104_is_subject_to: is subject to
- P104i_applies_to: applies to
- P105_right_held_by: right held by
- P105i_has_right_on: has right on
- P106_is_composed_of: is composed of
- P106i_forms_part_of: forms part of
- P107_has_current_or_former_member: has current or former member
- P107i_is_current_or_former_member_of: is current or former member of
- P108_has_produced: has produced
- P108i_was_produced_by: was produced by
- P109_has_current_or_former_curator: has current or former curator
- P109i_is_current_or_former_curator_of: is current or former curator of
- P110_augmented: augmented
- P110i_was_augmented_by: was augmented by
- P111_added: added
- P111i_was_added_by: was added by
- P112_diminished: diminished
- P112i_was_diminished_by: was diminished by
- P113_removed: removed
- P113i_was_removed_by: was removed by
- P121_overlaps_with: overlaps with
- P122_borders_with: borders with
- P123_resulted_in: resulted in
- P123i_resulted_from: resulted from
- P124_transformed: transformed
- P124i_was_transformed_by: was transformed by
- P125_used_object_of_type: used object of type
- P125i_was_type_of_object_used_in: was type of object used in
- P126_employed: employed
- P126i_was_employed_in: was employed in
- P127_has_broader_term: has broader term
- P127i_has_narrower_term: has narrower term
- P128_carries: carries
- P128i_is_carried_by: is carried by
- P129_is_about: is about
- P129i_is_subject_of: is subject of
- P130_shows_features_of: shows features of
- P130i_features_are_also_found_on: features are also found on
- P132_spatiotemporally_overlaps_with: spatiotemporally overlaps with
- P133_is_spatiotemporally_separated_from: is spatiotemporally separated from
- P134_continued: continued
- P134i_was_continued_by: was continued by
- P135_created_type: created type
- P135i_was_created_by: was created by
- P136_was_based_on: was based on
- P136i_supported_type_creation: supported type creation
- P137_exemplifies: exemplifies
- P137i_is_exemplified_by: is exemplified by
- P138_represents: represents
- P138i_has_representation: has representation
- P139_has_alternative_form: has alternative form
- P139i_is_alternative_form_of: is alternative form of
- P140_assigned_attribute_to: assigned attribute to
- P140i_was_attributed_by: was attributed by
- P141_assigned: assigned
- P141i_was_assigned_by: was assigned by
- P142_used_constituent: used constituent
- P142i_was_used_in: was used in
- P143_joined: joined
- P143i_was_joined_by: was joined by
- P144_joined_with: joined with
- P144i_gained_member_by: gained member by
- P145_separated: separated
- P145i_left_by: left by
- P146_separated_from: separated from
- P146i_lost_member_by: lost member by
- P147_curated: curated
- P147i_was_curated_by: was curated by
- P148_has_component: has component
- P148i_is_component_of: is component of
- P150_defines_typical_parts_of: defines typical parts of
- P150i_defines_typical_wholes_for: defines typical wholes for
- P151_was_formed_from: was formed from
- P151i_participated_in: participated in
- P152_has_parent: has parent
- P152i_is_parent_of: is parent of
- P156_occupies: occupies
- P156i_is_occupied_by: is occupied by
- P157_is_at_rest_relative_to: is at rest relative to
- P157i_provides_reference_space_for: provides reference space for
- P160_has_temporal_projection: has temporal projection
- P160i_is_temporal_projection_of: is temporal projection of
- P161_has_spatial_projection: has spatial projection
- P161i_is_spatial_projection_of: is spatial projection of
- P164_is_temporally_specified_by: is temporally specified by
- P164i_temporally_specifies: temporally specifies
- P165_incorporates: incorporates
- P165i_is_incorporated_in: is incorporated in
- P166_was_a_presence_of: was a presence of
- P166i_had_presence: had presence
- P167_was_within: was within
- P167i_includes: includes
- P168_place_is_defined_by: place is defined by
- P169i_spacetime_volume_is_defined_by: spacetime volume is defined by
- P170i_time_is_defined_by: time is defined by
- P171_at_some_place_within: at some place within
- P172_contains: contains
- P173_starts_before_or_with_the_end_of: starts before or with the end of
- P173i_ends_after_or_with_the_start_of: ends after or with the start of
- P174_starts_before_the_end_of: starts before the end of
- P174i_ends_after_the_start_of: ends after the start of
- P175_starts_before_or_with_the_start_of: starts before or with the start of
- P175i_starts_after_or_with_the_start_of: starts after or with the start of
- P176_starts_before_the_start_of: starts before the start of
- P176i_starts_after_the_start_of: starts after the start of
- P177_assigned_property_of_type: assigned property of type
- P177i_is_type_of_property_assigned: is type of property assigned
- P179_had_sales_price: had sales price
- P179i_was_sales_price_of: was sales price of
- P180_has_currency: has currency
- P180i_was_currency_of: was currency of
- P182_ends_before_or_with_the_start_of: ends before or with the start of
- P182i_starts_after_or_with_the_end_of: starts after or with the end of
- P183_ends_before_the_start_of: ends before the start of
- P183i_starts_after_the_end_of: starts after the end of
- P184_ends_before_or_with_the_end_of: ends before or with the end of
- P184i_ends_with_or_after_the_end_of: ends with or after the end of
- P185_ends_before_the_end_of: ends before the end of
- P185i_ends_after_the_end_of: ends after the end of
- P186_produced_thing_of_product_type: produced thing of product type
- P186i_is_produced_by: is produced by
- P187_has_production_plan: has production plan
- P187i_is_production_plan_for: is production plan for
- P188_requires_production_tool: requires production tool
- P188i_is_production_tool_for: is production tool for
- P189_approximates: approximates
- P189i_is_approximated_by: is approximated by
- P190_has_symbolic_content: has symbolic content
- P191_had_duration: had duration
- P191i_was_duration_of: was duration of
- P195_was_a_presence_of: was a presence of
- P195i_had_presence: had presence
- P196_defines: defines
- P196i_is_defined_by: is defined by
- P197_covered_parts_of: covered parts of
- P197i_was_partially_covered_by: was partially covered by
- P198_holds_or_supports: holds or supports
- P198i_is_held_or_supported_by: is held or supported by

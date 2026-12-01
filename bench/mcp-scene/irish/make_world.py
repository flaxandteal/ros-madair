#!/usr/bin/env python3
"""Build the Irish (ga, aiming at Ulster usage) version of the scene fixture world.

Reads the English world input (rm-bench-data/blind-rerun/world/input, itself
written from crates/ros-madair-mcp/tests/support/scene_world.rs) and writes
  <out>/input/{graphs,resources,vocabularies}   an emitter data_dir, every string tagged `ga`
  <out>/REVIEW-strings.md                        every string, source -> Irish, doubts flagged
  <out>/ground_truth.json                        names by id, for scoring

    make_world.py <src> <out> [--bilingual] [--corrections FILE | --no-corrections]
                              [--strings-json FILE]

--bilingual      keep the fixture's `en` beside the draft `ga` wherever the input
                 format has a slot per language (tile strings, vocabulary labels and
                 notes, collection labels, the model name, card and
                 widget labels). What has ONE slot: node names stay English (they sit
                 beside the English aliases); the record descriptors (name, description)
                 are Irish (docs/design/bilingual.md says why).
--corrections    a reviewer's corrections (written by site/apply_review.py), applied over
                 the tables below by string id. Default: corrections.json beside this
                 script, if it exists.
--strings-json   also write every string with its STABLE ID (see `sid` below) as JSON:
                 what the review site lists and what a correction names.

ALL THE IRISH HERE IS AN UNVERIFIED MACHINE DRAFT. `doubt` marks what the
author (a language model) was least sure of; the absence of a mark is not a
claim of correctness. A string a reviewer has passed or corrected is marked
`reviewed` instead (corrections.json).

String ids (stable: they name a key of a table in this file, never a position):
  model/<English name>            field/<English name>        collection/<English name>
  concept/<English pref label>    concept/<…>/alt/<English alt label>    concept/<…>/note
  record/<model>/<nn>/name        record/<model>/<nn>/description
  string/<first 10 hex of sha1(English source)>               account/event/<nn>
"""
import argparse, hashlib, json, os, sys, uuid, copy

_ap = argparse.ArgumentParser()
_ap.add_argument("src"); _ap.add_argument("out")
_ap.add_argument("--bilingual", action="store_true")
_ap.add_argument("--corrections"); _ap.add_argument("--no-corrections", action="store_true")
_ap.add_argument("--strings-json")
ARGS = _ap.parse_args() if __name__ == "__main__" else None
SRC = ARGS.src if ARGS else None
OUT = ARGS.out if ARGS else None
BILINGUAL = bool(ARGS and ARGS.bilingual)

# What the player tier cuts (the emit flags of bench/mcp-scene/results/blind-irish.md).
EXCLUDED_MODEL = "b6000000-0000-4000-8000-0000000000a0"       # Informant
EXCLUDED_NODEGROUP = "b1700000-0000-4000-8000-00000000000a"   # Person / Secret Notes

# (english source, irish, doubt or "")
MODELS = {
    "Person": ("Duine", ""),
    "Place": ("Áit", ""),
    "Event": ("Imeacht", "'Imeacht' for a game event; 'Eachtra' may be the more natural word in play"),
    "Group": ("Grúpa", "'Dream' or 'Buíon' might be more natural for a band of people"),
    "Rule": ("Riail", ""),
    "Informant": ("Brathadóir", "'Spiaire' is the other candidate"),
}
FIELDS = {
    "Label": ("Ainm", ""),
    "Also Known As": ("Leasainm", ""),
    "Role": ("Ról", "'Ceird' or 'Gairm' might fit an occupation better"),
    "Born": ("Rugadh", ""),
    "Lives In": ("Áit chónaithe", ""),
    "Member Of": ("Ball de", ""),
    "Handler": ("Láimhseálaí", "spycraft sense of 'handler'; unsure there is an established word"),
    "Secret Notes": ("Nótaí rúnda", ""),
    "Kind": ("Cineál", "Ulster often says 'Cineál' / 'Sórt'; kept the standard word"),
    "Within": ("Taobh istigh de", "Ulster 'taobh istigh de'; standard 'laistigh de'"),
    "When": ("Cá huair", "Ulster 'cá huair' for 'when'; standard 'cathain'"),
    "Took Place At": ("Áit an imeachta", ""),
    "Participants": ("Rannpháirtithe", ""),
    "Account": ("Cuntas", ""),
    "Seat": ("Ceanncheathrú", "for a guild's seat; 'Áras' is another option"),
    "Founded": ("Bunaíodh", ""),
    "Category": ("Catagóir", ""),
    "Text": ("Téacs", ""),
    "Watches": ("Ag faire ar", ""),
    "Cover": ("Bréagriocht", "for a spy's cover identity"),
}
COLLECTIONS = {
    "Roles": ("Róil", ""),
    "Place Types": ("Cineálacha Áite", ""),
    "Event Types": ("Cineálacha Imeachta", ""),
    "Rule Categories": ("Catagóirí Rialacha", ""),
}
# english pref label -> (irish, doubt, alt labels [(en, ga, doubt)], scope note (en, ga, doubt) or None)
CONCEPTS = {
    "Innkeeper": ("Óstóir", "", [("taverner", "tábhairneoir", "")],
                  ("Keeps an inn or tavern and its guests.",
                   "Duine a choinníonn teach ósta nó tábhairne agus a thugann aire dá chuid aíonna.",
                   "'dá chuid aíonna' (Ulster likes 'cuid' with a plural possessed noun)")),
    "Smith": ("Gabha", "", [("blacksmith", "gabha dubh", "")], None),
    "Warden": ("Maor", "'Maor' covers steward/warden/keeper; 'Coimeádaí' is the alternative", [], None),
    "Ferryman": ("Farantóir", "'farantóir' is in Ó Dónaill for ferryman but is rare; 'fear farantóireachta' / 'bádóir' are the alternatives", [], None),
    "Inn": ("Teach ósta", "", [], None),
    "Tower": ("Túr", "", [], ("A tall fortified structure.", "Foirgneamh ard daingnithe.", "")),
    "Village": ("Sráidbhaile", "", [], None),
    "Ford": ("Áth", "", [], None),
    "Battle": ("Cath", "", [], None),
    "Fire": ("Dóiteán", "a destructive fire; 'Tine' is just fire", [], None),
    "Meeting": ("Cruinniú", "", [], None),
    "Combat": ("Comhrac", "", [], None),
    "Morale": ("Meanma", "", [], None),
    "Travel": ("Taisteal", "", [], None),
}
# record id suffix by model -> (english name, irish name, doubt, english description, irish description, doubt)
# Descriptions marked NEW have no English original in the fixture: they were
# written for this world so that the stored prose holds inflected and mutated
# forms of the names; the "source" is the author's own English gloss.
RECORDS = {
    "person": {
        "01": ("Brannoc Reed", "Brannoc Ó Riada", "invented given name kept; surname swapped for an Ó-surname so it declines (gen. Bhrannoic Uí Riada)",
               "NEW: Innkeeper of the Gilded Eel in Hollowmere. He has been one of the Ferrymen since he was young, and Isolda often drinks at his place.",
               "Óstóir na hEascainne Órga i mBaile an Locha. Tá sé ar dhuine de na Farantóirí ó bhí sé óg, agus is minic Isolda ag ól tigh Bhrannoic.",
               "'tigh Bhrannoic' (at Brannoc's) is common in Ulster but check; genitive of an invented name is a guess"),
        "02": ("Brannoc Vale", "Brannoc Mac Dara", "surname swapped for a Mac-surname (gen. Bhrannoic Mhic Dara)",
               "NEW: Warden of Cael Tower. He fought at Marrow Ford and has stood guard ever since.",
               "Maor Thúr Chaeil. Throid sé ag Áth an Smeara agus tá sé ar garda ó shin.",
               "'Maor Thúr Chaeil': lenition of a definite proper noun in the genitive; 'ar garda' may want 'ar gharda'"),
        "03": ("Maera Tolland", "Maera Ní Tholainn", "invented; 'Ní Tholainn' is not a real surname (gen./voc. Mhaera)",
               "NEW: A smith in Hollowmere. She made a sword for Brannoc Mac Dara.",
               "Gabha i mBaile an Locha. Rinne sí claíomh do Bhrannoc Mac Dara.",
               ""),
        "04": ("Ysolde Marr", "Isolda Ní Mharra", "invented; 'Ní Mharra' is not a real surname",
               "NEW: A ferryman at Marrow Ford. She was seen at Cael Tower the night it was burned.",
               "Farantóir ag Áth an Smeara. Chonacthas í ag Túr Chaeil an oíche a dódh é.",
               "'a dódh é' (past autonomous of dóigh)"),
        "05": ("Dunmor Hale", "Dunmór Ó hEala", "invented; chosen for the h-prefix (gen. Dhunmóir Uí Eala)",
               "NEW: An innkeeper at Marrow Ford; he has no love for the Ferrymen.",
               "Óstóir ag Áth an Smeara; níl dáimh ar bith aige leis na Farantóirí.",
               "Ulster might say 'chan fhuil'; 'níl' kept as safe"),
    },
    "place": {
        "01": ("Hollowmere", "Baile an Locha", "translated freely ('the town of the lake'), not a rendering of 'hollow mere'; chosen so that it takes eclipsis (i mBaile an Locha)",
               "A fen village on the Mere road.", "Sráidbhaile seascainn ar bhóthar an Locha.", "'seascann' for fen"),
        "02": ("The Gilded Eel", "An Eascann Órga", "gen. na hEascainne Órga",
               "An inn by the water, known for its eel pie.", "Teach ósta cois uisce a bhfuil clú ar a phióg eascainne.",
               "'clú ar a phióg eascainne'; Ulster 'cois na habhna' not used"),
        "03": ("Cael Tower", "Túr Chaeil", "'Cael' kept and given a genitive 'Chaeil' by analogy; a native speaker may prefer 'Túr Caeil' or another shape",
               "A ruined tower above the ford.", "Túr ina fhothrach os cionn an átha.", ""),
        "04": ("Marrow Ford", "Áth an Smeara", "'smior' (marrow), gen. 'smeara'; the river is 'an Smior'",
               "The only crossing of the Marrow for a day's walk.", "An t-aon trasnú ar an Smior taobh istigh de shiúl lae.",
               "Ulster 'taobh istigh de'; 'trasnú' for a crossing place may want 'áit trasnaithe'"),
        "05": ("Greywatch", "An Fhaire Liath", "'the grey watch'; gen. na Faire Léithe",
               "A watch tower, still garrisoned.", "Túr faire a bhfuil garastún ann go fóill.", "Ulster 'go fóill' (standard also 'fós')"),
    },
    "event": {
        "01": ("The Burning of Cael Tower", "Dó Thúr Chaeil", "verbal noun 'dó' + lenited definite genitive", "", "", ""),
        "02": ("The Ferrymen's Moot", "Dáil na bhFarantóirí", "'dáil' for an assembly; genitive plural with eclipsis", "", "", ""),
        "03": ("Skirmish at Marrow Ford", "An Scirmis ag Áth an Smeara", "'scirmis' is a dictionary word but bookish; 'An Troid ag Áth an Smeara' is plainer", "", "", ""),
        "04": ("The Founding Feast", "Féasta an Bhunaithe", "'bunú', gen. 'bunaithe'", "", "", ""),
        "05": ("A Quiet Bargain", "Margadh Ciúin", "", "", "", ""),
        "06": ("The Long Watch", "An Fhaire Fhada", "", "", "", ""),
    },
    "group": {
        "01": ("The Ferrymen", "Na Farantóirí", "see 'Farantóir'",
               "Those who work the Marrow crossings.", "Iad siúd a oibríonn na trasnuithe ar an Smior.", "plural 'trasnuithe'"),
    },
    "rule": {
        "01": ("Morale", "Meanma", "", "", "", ""),
        "02": ("Dual Weapons", "Dhá Arm", "'two weapons'; no established game term known to the author", "", "", ""),
        "03": ("Travel by Water", "Taisteal ar Uisce", "", "", "", ""),
    },
    "informant": {
        "01": ("Sable Wren", "Sable Dreoilín", "given name kept, surname translated ('wren')",
               "A pedlar who is not one.", "Mangaire nach mangaire í.", ""),
    },
}
# other string values in tiles: english -> (irish, doubt)
STRINGS = {
    "Old Bran": ("Sean-Bhran", "'Bran' as the short form; lenited after 'sean-'"),
    "the Eel": ("an Eascann", ""),
    "smuggles saltpetre": ("bíonn sé ag smuigleáil sailpítir", "'sailpítear', gen. 'sailpítir'"),
    "pedlar": ("mangaire", ""),
    "The tower burned for two nights. Nobody saw who set it.":
        ("Bhí an túr trí thine ar feadh dhá oíche. Chan fhaca duine ar bith cé a chuir an tine leis.",
         "Ulster negative 'chan fhaca'; 'cé a chuir an tine leis' may want 'cé a chuir trí thine é'"),
    "Enemies must pass a WIL save to avoid fleeing when they take their first casualty, and again when they lose half their number.":
        ("Caithfidh naimhde sábháil WIL a dhéanamh le gan teitheadh nuair a chailleann siad an chéad duine, agus arís nuair a chailleann siad leath a líon.",
         "game terms: 'sábháil WIL' keeps the English stat code; 'le gan teitheadh' (Ulster 'le' + verbal noun for purpose) is a guess; no published Irish Cairn terminology was consulted"),
    "An attacker with a weapon in each hand rolls both damage dice and keeps the higher.":
        ("Ionsaitheoir a bhfuil arm i ngach lámh aige, caitheann sé an dá dhísle damáiste agus coinníonn sé an ceann is airde.",
         "'i ngach lámh' (dative 'láimh' also possible); 'dísle damáiste'"),
    "Crossing a ford in flood needs a STR save; on a failure the character is swept downstream.":
        ("Le háth a thrasnú agus tuile ann, tá sábháil STR de dhíth; má theipeann ar an charachtar, scuabtar leis an tsruth é.",
         "Ulster 'de dhíth' (needed) and lenition after preposition + article ('ar an charachtar'); 'leis an tsruth'"),
}
# NEW accounts added to events that had none, so more running text mentions people and places.
NEW_ACCOUNTS = {
    "02": ("NEW: The ferrymen gathered in the Gilded Eel to settle the tolls of the ford. Maera was present as a witness.",
           "Chruinnigh na farantóirí san Eascann Órga le táillí an átha a shocrú. Bhí Maera i láthair mar fhinné.", ""),
    "03": ("NEW: Robbers attacked the ford; Brannoc Mac Dara drove them off.",
           "Rinne robálaithe ionsaí ar an áth; chuir Brannoc Mac Dara an ruaig orthu.", ""),
}

NS = uuid.UUID("5a1e0000-0000-4000-8000-000000000000")


def ga(text):
    return {"ga": {"direction": "ltr", "value": text}}


def sid_string(en):
    return "string/" + hashlib.sha1(en.encode("utf-8")).hexdigest()[:10]


# ---- corrections: a reviewer's changes, by string id -----------------------
REVIEWED = {}  # sid -> {"status": "ok" | "change", "note": str}


def draft(sid):
    """The current Irish draft of a world string, by id (KeyError if there is none)."""
    return _slot(sid)[0]()


def set_draft(sid, text):
    _slot(sid)[1](text)


def _slot(sid):
    p = sid.split("/")

    def cell(table, key, i):
        row = table[key]

        def put(text):
            table[key] = row[:i] + (text,) + row[i + 1:]
        return (lambda: row[i]), put
    kind = p[0]
    if kind in ("model", "field", "collection") and len(p) == 2:
        return cell({"model": MODELS, "field": FIELDS, "collection": COLLECTIONS}[kind], p[1], 0)
    if kind == "concept" and len(p) == 2:
        return cell(CONCEPTS, p[1], 0)
    if kind == "concept" and len(p) == 4 and p[2] == "alt":
        ir, doubt, alts, note = CONCEPTS[p[1]]
        i = [a[0] for a in alts].index(p[3])

        def put(text):
            new = list(alts)
            new[i] = (alts[i][0], text, alts[i][2])
            CONCEPTS[p[1]] = (ir, doubt, new, note)
        return (lambda: alts[i][1]), put
    if kind == "concept" and len(p) == 3 and p[2] == "note":
        ir, doubt, alts, note = CONCEPTS[p[1]]
        if note is None:
            raise KeyError(sid)

        def put(text):
            CONCEPTS[p[1]] = (ir, doubt, alts, (note[0], text, note[2]))
        return (lambda: note[1]), put
    if kind == "record" and len(p) == 4 and p[3] in ("name", "description"):
        if p[3] == "description" and not RECORDS[p[1]][p[2]][4]:
            raise KeyError(sid)
        return cell(RECORDS[p[1]], p[2], 1 if p[3] == "name" else 4)
    if kind == "string" and len(p) == 2:
        for en in STRINGS:
            if sid_string(en) == sid:
                return cell(STRINGS, en, 0)
    if kind == "account" and len(p) == 3 and p[1] == "event":
        return cell(NEW_ACCOUNTS, p[2], 1)
    raise KeyError(sid)


def apply_corrections(path):
    """Apply corrections.json over the tables. A correction whose `was` is not
    the table's current draft is stale: refuse, rather than overwrite a string
    that has moved since the reviewer saw it."""
    doc = json.load(open(path, encoding="utf-8"))
    n = 0
    for sid, c in sorted(doc.get("strings", {}).items()):
        try:
            cur = draft(sid)
        except (KeyError, ValueError, IndexError):
            continue  # not a world string (a question, a sample, interface text)
        if c.get("ga") and c["ga"] != cur:
            if c.get("was") is not None and c["was"] != cur:
                sys.exit(f"corrections: {sid} was reviewed as {c['was']!r} but the draft is now {cur!r}; refusing")
            set_draft(sid, c["ga"])
            n += 1
        REVIEWED[sid] = {"status": c.get("status", "change" if c.get("ga") else "ok"), "note": c.get("note", "")}
    return n


def main():
    corrections = None if ARGS.no_corrections else (
        ARGS.corrections or os.path.join(os.path.dirname(os.path.abspath(__file__)), "corrections.json"))
    if corrections and os.path.exists(corrections):
        print(f"{apply_corrections(corrections)} corrections applied from {corrections}; {len(REVIEWED)} strings reviewed")
    elif ARGS.corrections:
        sys.exit(f"no such file: {ARGS.corrections}")

    inp = os.path.join(OUT, "input")
    for d in ("graphs", "vocabularies"):
        os.makedirs(os.path.join(inp, d), exist_ok=True)
    review = []  # rows, in the order written

    def row(sid, sec, src, ir, doubt, **where):
        new = src.startswith("NEW: ")
        review.append({"id": sid, "section": sec, "source": src, "ga": ir, "doubt": doubt, "new": new,
                       "where": {k: v for k, v in where.items() if v}})

    # ---- graphs: model and field display names; aliases stay (identifiers)
    gdir = os.path.join(SRC, "graphs")
    field_where = {}
    for fn in sorted(os.listdir(gdir)):
        doc = json.load(open(os.path.join(gdir, fn)))
        for g in doc["graph"]:
            en = g["name"]
            if BILINGUAL:
                # The model name has a slot per language. Node names and the root's do
                # not (a plain string in alizarin): they stay English, and the field
                # names go where Arches keeps a translatable field label, the card
                # (per nodegroup) and the widget (per node).
                g["name"] = {"en": en, "ga": MODELS[en][0]}
                cards, widgets = [], []
            else:
                g["name"] = MODELS[en][0]
                g["root"]["name"] = MODELS[en][0]
            row(f"model/{en}", "Model names", en, MODELS[en][0], MODELS[en][1], graph=g["graphid"])
            for n in g["nodes"]:
                name = n["name"]
                if name == en:
                    if not BILINGUAL:
                        n["name"] = MODELS[en][0]
                elif name.endswith(" group"):
                    f = name[:-6]
                    if BILINGUAL:
                        cards.append({
                            "active": True, "cardid": str(uuid.uuid5(NS, "card/" + n["nodeid"])),
                            "component_id": "f05e4d3a-53c1-11e8-b0ea-784f435179ea", "constraints": [],
                            "graph_id": g["graphid"], "helpenabled": False, "helptext": {"en": ""},
                            "helptitle": {"en": ""}, "instructions": {"en": ""},
                            "name": {"en": f, "ga": FIELDS[f][0]}, "nodegroup_id": n["nodegroup_id"],
                            "sortorder": n.get("sortorder"), "visible": True})
                    else:
                        n["name"] = FIELDS[f][0] + " (grúpa)"
                else:
                    field_where.setdefault(name, []).append(
                        {"graph": g["graphid"], "nodegroup": n["nodegroup_id"], "node": n["nodeid"], "alias": n["alias"]})
                    if BILINGUAL:
                        widgets.append({
                            "card_id": str(uuid.uuid5(NS, "card/" + n["nodegroup_id"])), "config": {},
                            "id": str(uuid.uuid5(NS, "widget/" + n["nodeid"])),
                            "label": {"en": name, "ga": FIELDS[name][0]}, "node_id": n["nodeid"],
                            "sortorder": 0, "visible": True, "widget_id": "10000000-0000-0000-0000-000000000001"})
                    else:
                        n["name"] = FIELDS[name][0]
            if BILINGUAL:
                g["cards"], g["cards_x_nodes_x_widgets"] = cards, widgets
        json.dump(doc, open(os.path.join(inp, "graphs", fn), "w"), ensure_ascii=False)
    for en, (ir, doubt) in FIELDS.items():
        row(f"field/{en}", "Field names", en, ir, doubt, fields=field_where.get(en))

    # ---- vocabulary
    vocab = json.load(open(os.path.join(SRC, "vocabularies", "vocab.json")))
    concept_names = {}

    def both(orig, new):
        """`new` (the ga slot) beside the fixture's own languages, or alone."""
        return {**orig, **new} if BILINGUAL else new
    for coll in vocab:
        en = coll["prefLabels"]["en"]["value"]
        coll["prefLabels"] = both(coll["prefLabels"], {"ga": {"id": "", "value": COLLECTIONS[en][0]}})
        row(f"collection/{en}", "Vocabulary names", en, COLLECTIONS[en][0], COLLECTIONS[en][1], collection=coll["id"])
        for cid, c in coll["concepts"].items():
            en = c["prefLabels"]["en"]["value"]
            ir, doubt, alts, note = CONCEPTS[en]
            c["prefLabels"] = both(c["prefLabels"], {"ga": {"id": str(uuid.uuid5(NS, f"{cid}/{ir}/ga")), "value": ir}})
            concept_names[cid] = ir
            row(f"concept/{en}", "Vocabulary terms", en, ir, doubt, concept=cid, collection=coll["id"])
            en_alts, en_notes = c.pop("altLabels", None) or {}, c.pop("scopeNotes", None) or {}
            if alts:
                c["altLabels"] = both(en_alts, {"ga": [{"id": "", "value": a[1]} for a in alts]})
                for a in alts:
                    row(f"concept/{en}/alt/{a[0]}", "Vocabulary terms (alternative labels)", a[0], a[1], a[2],
                        concept=cid, collection=coll["id"])
            if note:
                c["scopeNotes"] = both(en_notes, {"ga": [{"id": "", "value": note[1]}]})
                row(f"concept/{en}/note", "Vocabulary scope notes", note[0], note[1], note[2],
                    concept=cid, collection=coll["id"])
    json.dump(vocab, open(os.path.join(inp, "vocabularies", "vocab.json"), "w"), ensure_ascii=False)

    # ---- resources
    truth = {"names": {}, "concepts": concept_names}
    rdir = os.path.join(SRC, "resources")
    for slug in sorted(os.listdir(rdir)):
        doc = json.load(open(os.path.join(rdir, slug, "r.json")))
        for r in doc["business_data"]["resources"]:
            ri = r["resourceinstance"]
            rid = ri["resourceinstanceid"]
            nn = rid[-2:]
            en_name, name, ndoubt, en_desc, desc, ddoubt = RECORDS[slug][nn]
            assert ri["name"] == en_name, (ri["name"], en_name)
            row(f"record/{slug}/{nn}/name", f"Record names ({slug})", en_name, name, ndoubt,
                resource=rid, graph=ri["graph_id"])
            if desc:
                row(f"record/{slug}/{nn}/description", f"Descriptions ({slug})", en_desc, desc, ddoubt,
                    resource=rid, graph=ri["graph_id"])
            # The descriptors have ONE slot: alizarin flattens a language-keyed
            # `descriptors` on load ("en", else the lowest key) and the emitter writes
            # that one name and description. In the bilingual head the slot is given to
            # the Irish (it is the draft under review, and the descriptions are where its
            # inflected forms are); the English name is still in the record's label tile.
            # An English description has nowhere to go: it is in --strings-json only.
            ri["name"] = name
            ri["descriptors"] = {"ga": {"name": name, "description": desc, "map_popup": ""}}
            truth["names"][rid] = name
            for t in r["tiles"]:
                for k, v in list(t["data"].items()):
                    if isinstance(v, dict) and "en" in v:
                        en = v["en"]["value"]
                        if en == en_name:
                            t["data"][k] = {**v, **ga(name)} if BILINGUAL else ga(name)
                        else:
                            ir, doubt = STRINGS[en]
                            t["data"][k] = {**v, **ga(ir)} if BILINGUAL else ga(ir)
                            row(sid_string(en), f"Field text ({slug}: {name})", en, ir, doubt, resource=rid,
                                graph=ri["graph_id"], nodegroup=t["nodegroup_id"], node=k)
            if slug == "event" and nn in NEW_ACCOUNTS:
                en, ir, doubt = NEW_ACCOUNTS[nn]
                graph = ri["graph_id"]
                node = graph[:2] + "500000-0000-4000-8000-00000000000b"
                # No English original: the tile holds the Irish alone in either mode.
                r["tiles"].append({
                    "tileid": "50" + rid[2:], "nodegroup_id": graph[:2] + "500000-0000-4000-8000-00000000000a",
                    "parenttile_id": None, "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": None,
                    "data": {node: ga(ir)}})
                row(f"account/event/{nn}", f"Field text ({slug}: {name})", en, ir, doubt, resource=rid,
                    graph=graph, nodegroup=graph[:2] + "500000-0000-4000-8000-00000000000a", node=node)
        os.makedirs(os.path.join(inp, "resources", slug), exist_ok=True)
        json.dump(doc, open(os.path.join(inp, "resources", slug, "r.json"), "w"), ensure_ascii=False)

    json.dump(truth, open(os.path.join(OUT, "ground_truth.json"), "w"), ensure_ascii=False, indent=1)

    # ---- the review table
    seen, lines = set(), []
    section = None
    for r in review:
        sec, src, ir, doubt = r["section"], r["source"], r["ga"], r["doubt"]
        if (sec, src, ir) in seen:
            continue
        seen.add((sec, src, ir))
        if sec != section:
            lines.append(f"\n### {sec}\n\n| source (English) | Irish (draft) | doubt |\n|---|---|---|")
            section = sec
        esc = lambda s: s.replace("|", "\\|")
        rv = REVIEWED.get(r["id"])
        if rv:
            mark = f"reviewed ({rv['status']})" + (f": {esc(rv['note'])}" if rv["note"] else "")
        else:
            mark = ("**" + esc(doubt) + "**") if doubt else ""
        lines.append(f"| {esc(src)} | {esc(ir)} | {mark} |")
    open(os.path.join(OUT, "REVIEW-strings.md"), "w").write("\n".join(lines) + "\n")
    n_doubt = sum(1 for r in review if r["doubt"])
    print(f"{len(seen)} strings, {n_doubt} with a doubt flagged")

    if ARGS.strings_json:
        # One entry per id (the model's name is also its first record tile's label, a
        # string used twice has one id): the places are collected in `where`.
        by_id = {}
        for r in review:
            e = by_id.setdefault(r["id"], {**r, "where": []})
            if r["where"]:
                e["where"].append(r["where"])
        for sid, e in by_id.items():
            assert draft(sid) == e["ga"], sid
            if sid in REVIEWED:
                e["reviewed"] = REVIEWED[sid]
        json.dump({"bilingual": BILINGUAL, "excluded_model": EXCLUDED_MODEL, "excluded_nodegroup": EXCLUDED_NODEGROUP,
                   "strings": list(by_id.values())},
                  open(ARGS.strings_json, "w", encoding="utf-8"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()

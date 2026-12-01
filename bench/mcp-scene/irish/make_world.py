#!/usr/bin/env python3
"""Build the Irish (ga, aiming at Ulster usage) version of the scene fixture world.

Reads the English world input (rm-bench-data/blind-rerun/world/input, itself
written from crates/ros-madair-mcp/tests/support/scene_world.rs) and writes
  <out>/input/{graphs,resources,vocabularies}   an emitter data_dir, every string tagged `ga`
  <out>/REVIEW-strings.md                        every string, source -> Irish, doubts flagged
  <out>/ground_truth.json                        names by id, for scoring

ALL THE IRISH HERE IS AN UNVERIFIED MACHINE DRAFT. `doubt` marks what the
author (a language model) was least sure of; the absence of a mark is not a
claim of correctness.
"""
import json, os, sys, uuid, copy

SRC = sys.argv[1]
OUT = sys.argv[2]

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


def main():
    inp = os.path.join(OUT, "input")
    for d in ("graphs", "vocabularies"):
        os.makedirs(os.path.join(inp, d), exist_ok=True)
    review = []  # (section, source, irish, doubt)

    # ---- graphs: model and field display names; aliases stay (identifiers)
    gdir = os.path.join(SRC, "graphs")
    for fn in sorted(os.listdir(gdir)):
        doc = json.load(open(os.path.join(gdir, fn)))
        for g in doc["graph"]:
            en = g["name"]
            g["name"] = MODELS[en][0]
            g["root"]["name"] = MODELS[en][0]
            review.append(("Model names", en, MODELS[en][0], MODELS[en][1]))
            for n in g["nodes"]:
                name = n["name"]
                if name == en:
                    n["name"] = MODELS[en][0]
                elif name.endswith(" group"):
                    n["name"] = FIELDS[name[:-6]][0] + " (grúpa)"
                else:
                    n["name"] = FIELDS[name][0]
        json.dump(doc, open(os.path.join(inp, "graphs", fn), "w"), ensure_ascii=False)
    for en, (ir, doubt) in FIELDS.items():
        review.append(("Field names", en, ir, doubt))

    # ---- vocabulary
    vocab = json.load(open(os.path.join(SRC, "vocabularies", "vocab.json")))
    concept_names = {}
    for coll in vocab:
        en = coll["prefLabels"]["en"]["value"]
        coll["prefLabels"] = {"ga": {"id": "", "value": COLLECTIONS[en][0]}}
        review.append(("Vocabulary names", en, COLLECTIONS[en][0], COLLECTIONS[en][1]))
        for cid, c in coll["concepts"].items():
            en = c["prefLabels"]["en"]["value"]
            ir, doubt, alts, note = CONCEPTS[en]
            c["prefLabels"] = {"ga": {"id": str(uuid.uuid5(NS, f"{cid}/{ir}/ga")), "value": ir}}
            concept_names[cid] = ir
            review.append(("Vocabulary terms", en, ir, doubt))
            c.pop("altLabels", None)
            c.pop("scopeNotes", None)
            if alts:
                c["altLabels"] = {"ga": [{"id": "", "value": a[1]} for a in alts]}
                for a in alts:
                    review.append(("Vocabulary terms (alternative labels)", a[0], a[1], a[2]))
            if note:
                c["scopeNotes"] = {"ga": [{"id": "", "value": note[1]}]}
                review.append(("Vocabulary scope notes", note[0], note[1], note[2]))
    json.dump(vocab, open(os.path.join(inp, "vocabularies", "vocab.json"), "w"), ensure_ascii=False)

    # ---- resources
    truth = {"names": {}, "concepts": concept_names}
    rdir = os.path.join(SRC, "resources")
    for slug in sorted(os.listdir(rdir)):
        doc = json.load(open(os.path.join(rdir, slug, "r.json")))
        for r in doc["business_data"]["resources"]:
            ri = r["resourceinstance"]
            rid = ri["resourceinstanceid"]
            en_name, name, ndoubt, en_desc, desc, ddoubt = RECORDS[slug][rid[-2:]]
            assert ri["name"] == en_name, (ri["name"], en_name)
            review.append((f"Record names ({slug})", en_name, name, ndoubt))
            if desc:
                review.append((f"Descriptions ({slug})", en_desc, desc, ddoubt))
            ri["name"] = name
            ri["descriptors"] = {"ga": {"name": name, "description": desc, "map_popup": ""}}
            truth["names"][rid] = name
            for t in r["tiles"]:
                for k, v in list(t["data"].items()):
                    if isinstance(v, dict) and "en" in v:
                        en = v["en"]["value"]
                        if en == en_name:
                            t["data"][k] = ga(name)
                        else:
                            ir, doubt = STRINGS[en]
                            t["data"][k] = ga(ir)
                            review.append((f"Field text ({slug}: {name})", en, ir, doubt))
            if slug == "event" and rid[-2:] in NEW_ACCOUNTS:
                en, ir, doubt = NEW_ACCOUNTS[rid[-2:]]
                graph = ri["graph_id"]
                r["tiles"].append({
                    "tileid": "50" + rid[2:], "nodegroup_id": graph[:2] + "500000-0000-4000-8000-00000000000a",
                    "parenttile_id": None, "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": None,
                    "data": {graph[:2] + "500000-0000-4000-8000-00000000000b": ga(ir)}})
                review.append((f"Field text ({slug}: {name})", en, ir, doubt))
        os.makedirs(os.path.join(inp, "resources", slug), exist_ok=True)
        json.dump(doc, open(os.path.join(inp, "resources", slug, "r.json"), "w"), ensure_ascii=False)

    json.dump(truth, open(os.path.join(OUT, "ground_truth.json"), "w"), ensure_ascii=False, indent=1)

    # ---- the review table
    seen, lines = set(), []
    section = None
    for sec, src, ir, doubt in review:
        if (sec, src, ir) in seen:
            continue
        seen.add((sec, src, ir))
        if sec != section:
            lines.append(f"\n### {sec}\n\n| source (English) | Irish (draft) | doubt |\n|---|---|---|")
            section = sec
        esc = lambda s: s.replace("|", "\\|")
        lines.append(f"| {esc(src)} | {esc(ir)} | {('**' + esc(doubt) + '**') if doubt else ''} |")
    open(os.path.join(OUT, "REVIEW-strings.md"), "w").write("\n".join(lines) + "\n")
    n_doubt = sum(1 for _, _, _, d in review if d)
    print(f"{len(seen)} strings, {n_doubt} with a doubt flagged")


main()

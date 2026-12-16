// SPDX-License-Identifier: AGPL-3.0-or-later
//! The matcher's rules on a small hand-made vocabulary:
//!
//! ```text
//! Materials (collection, context only)
//!   Metals        -> gold, silver (alt "argent"), mercury (alt "quicksilver")
//!   Plastic       -> By colour -> gold
//! Colours (collection, context only)
//!   Yellow        -> gold
//! Alloys          -> electrum, which is ALSO under Metals (two parents)
//! ```

use ros_madair_resolve::{
    describe, resolve, score, Decay, Guess, Index, IndexOptions, Item, LabelKind, Params, Status,
};

fn index() -> Index {
    let pref = LabelKind::Preferred;
    let items = vec![
        Item::new("materials")
            .label(pref, "Materials")
            .context_only(),
        Item::new("colours").label(pref, "Colours").context_only(),
        Item::new("metals")
            .label(pref, "Metals")
            .parent("materials"),
        Item::new("plastic")
            .label(pref, "Plastic")
            .parent("materials"),
        Item::new("by-colour")
            .label(pref, "By colour")
            .parent("plastic"),
        Item::new("yellow").label(pref, "Yellow").parent("colours"),
        Item::new("alloys").label(pref, "Alloys"),
        Item::new("gold-metal")
            .label(pref, "gold")
            .parent("metals")
            .note("A soft yellow precious metal used for coins and jewellery."),
        Item::new("gold-plastic")
            .label(pref, "gold")
            .parent("by-colour"),
        Item::new("gold-colour")
            .label(pref, "gold")
            .parent("yellow")
            .note("A deep lustrous yellow."),
        Item::new("silver")
            .label(pref, "silver")
            .label(LabelKind::Alternative, "argent")
            .parent("metals"),
        Item::new("mercury")
            .label(pref, "mercury")
            .label(LabelKind::Alternative, "quicksilver")
            .parent("metals")
            .note("A heavy silvery metal, liquid at room temperature."),
        Item::new("electrum")
            .label(pref, "electrum")
            .parent("alloys")
            .parent("metals"),
        Item::new("argent-colour")
            .label(pref, "argent")
            .parent("colours"),
    ];
    Index::build(items, &IndexOptions::default())
}

fn ids(ix: &Index, out: &ros_madair_resolve::Outcome) -> Vec<String> {
    let mut v: Vec<String> = out
        .candidates
        .iter()
        .map(|c| ix.item(c.item).id.clone())
        .collect();
    v.sort();
    v
}

fn all(_: usize) -> bool {
    true
}

#[test]
fn a_bare_homonym_is_ambiguous_with_exactly_its_senses() {
    let ix = index();
    let out = resolve(&ix, &Guess::new("gold"), &Params::default(), &all, 20);
    assert_eq!(out.status, Status::Ambiguous);
    assert_eq!(
        ids(&ix, &out),
        ["gold-colour", "gold-metal", "gold-plastic"]
    );
    // The tie is exact: same total, same leaf.
    assert!(out
        .candidates
        .iter()
        .all(|c| c.score == out.candidates[0].score));
}

#[test]
fn a_hint_resolves_it_structured_path_or_flat() {
    let ix = index();
    let p = Params::default();
    for guess in [
        Guess::new("gold").under("metals"),
        Guess::new("gold").under("materials > metals"),
        Guess::new("Materials > Metals > Gold"),
        Guess::new("gold metal"),
    ] {
        let out = resolve(&ix, &guess, &p, &all, 20);
        assert_eq!(out.status, Status::Resolved, "{guess:?}");
        assert_eq!(ids(&ix, &out), ["gold-metal"], "{guess:?}");
    }
    let out = resolve(&ix, &Guess::new("gold").under("plastic"), &p, &all, 20);
    assert_eq!(ids(&ix, &out), ["gold-plastic"]);
    let out = resolve(&ix, &Guess::new("gold").under("yellow"), &p, &all, 20);
    assert_eq!(ids(&ix, &out), ["gold-colour"]);
}

#[test]
fn a_hint_that_separates_nothing_leaves_it_ambiguous() {
    let ix = index();
    // A hint sharing nothing (no word, no trigram) with any ancestor.
    let out = resolve(
        &ix,
        &Guess::new("gold").under("qqq"),
        &Params::default(),
        &all,
        20,
    );
    assert_eq!(out.status, Status::Ambiguous);
    assert_eq!(out.candidates.len(), 3);
}

/// A known weakness, pinned so a change to it is deliberate: context is scored
/// with trigram overlap too, so a hint that merely LOOKS a little like one
/// ancestor ("heritage" / "Materials" share `eri`) separates the senses by a
/// sliver and the tie is gone. `Params::context_floor` switches that off, but
/// it is 0 by default because on the spike's queries weak lookalike hints help
/// more often than not ("colour" against `colors`): a floor of 0.3 costs 1.5
/// points of homonym-with-hint top-1 on the dev half (`resolve_eval`).
#[test]
fn a_weak_lookalike_hint_can_break_a_tie() {
    let ix = index();
    let out = resolve(
        &ix,
        &Guess::new("gold").under("heritage"),
        &Params::default(),
        &all,
        20,
    );
    assert_ne!(out.candidates.len(), 3);
    let s = score(
        &ix,
        &Guess::new("gold").under("heritage"),
        &Params::default(),
    );
    let c = s.context[ix.position("gold-metal").unwrap()];
    assert!(c > 0.0 && c < 0.2, "{c}");
    // With a floor the hint counts for nothing and the tie stands.
    let floored = Params {
        context_floor: 0.3,
        ..Params::default()
    };
    let out = resolve(
        &ix,
        &Guess::new("gold").under("heritage"),
        &floored,
        &all,
        20,
    );
    assert_eq!(out.status, Status::Ambiguous);
    assert_eq!(out.candidates.len(), 3);
}

#[test]
fn scope_is_applied_before_the_tie_is_judged() {
    let ix = index();
    let metal_only = |i: usize| ix.item(i).id != "gold-plastic" && ix.item(i).id != "gold-colour";
    let out = resolve(
        &ix,
        &Guess::new("gold"),
        &Params::default(),
        &metal_only,
        20,
    );
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&ix, &out), ["gold-metal"]);
}

#[test]
fn a_preferred_label_beats_the_same_word_as_an_alternative() {
    let ix = index();
    let out = resolve(&ix, &Guess::new("argent"), &Params::default(), &all, 20);
    // "argent" names the colour and is only a synonym of silver: no tie.
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&ix, &out), ["argent-colour"]);
    let c = out.candidates[0];
    assert_eq!(
        ix.item(c.item).labels[c.via.unwrap()].kind,
        LabelKind::Preferred
    );
    // With the hint, the synonym wins and says what matched.
    let out = resolve(
        &ix,
        &Guess::new("argent").under("metals"),
        &Params::default(),
        &all,
        20,
    );
    assert_eq!(ids(&ix, &out), ["silver"]);
    let c = out.candidates[0];
    assert_eq!(
        ix.item(c.item).labels[c.via.unwrap()].kind,
        LabelKind::Alternative
    );
}

#[test]
fn every_parent_gives_context() {
    let ix = index();
    let e = ix.position("electrum").unwrap();
    let ancestors: Vec<&str> = ix
        .ancestors(e)
        .iter()
        .map(|a| ix.item(a.item as usize).id.as_str())
        .collect();
    assert!(
        ancestors.contains(&"alloys")
            && ancestors.contains(&"metals")
            && ancestors.contains(&"materials")
    );
    assert_eq!(ix.paths(e, 8).len(), 2);
    let p = Params::default();
    for hint in ["alloys", "metals", "materials"] {
        let s = score(&ix, &Guess::new("electrum").under(hint), &p);
        assert!(s.context[e] > 0.9, "{hint}: {}", s.context[e]);
    }
}

#[test]
fn a_misspelling_still_resolves_and_nonsense_is_unmatched() {
    let ix = index();
    let p = Params::default();
    let out = resolve(&ix, &Guess::new("mercurry"), &p, &all, 20);
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&ix, &out), ["mercury"]);
    let out = resolve(&ix, &Guess::new("zzzz"), &p, &all, 20);
    assert_eq!(out.status, Status::Unmatched);
    assert!(out.candidates.is_empty());
    // Weak evidence: unmatched, but the nearest are offered.
    let out = resolve(&ix, &Guess::new("merchant"), &p, &all, 20);
    assert_eq!(out.status, Status::Unmatched);
}

#[test]
fn caller_alternatives_take_the_best_per_candidate_and_say_which() {
    // No stored synonym for "hydrargyrum"; the caller supplies its own.
    let ix = index();
    let p = Params::default();
    let guess = Guess::any(["hydrargyrum", "mercury", "liquid silver"]);
    let out = resolve(&ix, &guess, &p, &all, 20);
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&ix, &out), ["mercury"]);
    assert_eq!(out.candidates[0].alternative, 1);
    // Max, not sum: the score is that of the one alternative alone.
    let alone = resolve(&ix, &Guess::new("mercury"), &p, &all, 20);
    assert_eq!(out.candidates[0].score, alone.candidates[0].score);
}

#[test]
fn a_tie_across_alternatives_is_still_ambiguous() {
    let ix = index();
    // "silver" names one concept, "electrum" another: the alternatives reach
    // different candidates with the same evidence, so nothing is picked.
    let out = resolve(
        &ix,
        &Guess::any(["silver", "electrum"]),
        &Params::default(),
        &all,
        20,
    );
    assert_eq!(out.status, Status::Ambiguous);
    assert_eq!(ids(&ix, &out), ["electrum", "silver"]);
    let alts: Vec<usize> = out.candidates.iter().map(|c| c.alternative).collect();
    assert!(alts.contains(&0) && alts.contains(&1));
}

#[test]
fn alternative_hints_take_the_best_too() {
    let ix = index();
    let guess = Guess::new("gold").under("polymers").under("plastic");
    let out = resolve(&ix, &guess, &Params::default(), &all, 20);
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&ix, &out), ["gold-plastic"]);
}

#[test]
fn narrowing_weights_a_tight_ancestor_above_a_broad_one() {
    let ix = index();
    let p = Params {
        decay: Decay::Narrowing,
        ..Params::default()
    };
    let g = ix.position("gold-plastic").unwrap();
    let narrow = score(&ix, &Guess::new("gold").under("by colour"), &p).context[g];
    let broad = score(&ix, &Guess::new("gold").under("materials"), &p).context[g];
    assert!(narrow > broad, "{narrow} vs {broad}");
    assert!(
        ix.narrowing(ix.position("by-colour").unwrap())
            > ix.narrowing(ix.position("materials").unwrap())
    );
}

#[test]
fn context_only_items_are_never_candidates() {
    let ix = index();
    let out = resolve(&ix, &Guess::new("materials"), &Params::default(), &all, 20);
    assert!(out.candidates.iter().all(|c| ix.item(c.item).selectable));
    assert_ne!(ids(&ix, &out), ["materials"]);
}

#[test]
fn descriptions_rank_by_scope_note_and_never_resolve() {
    let ix = index();
    let c = describe(&ix, "the precious yellow metal", &all, 5).expect("notes present");
    assert_eq!(ix.item(c[0].item).id, "gold-metal");
    // Without any note there is nothing to match against: None, not a guess.
    let bare = Index::build(
        vec![Item::new("a").label(LabelKind::Preferred, "gold")],
        &IndexOptions::default(),
    );
    assert!(describe(&bare, "the precious yellow metal", &all, 5).is_none());
}

/// **Hidden labels** (`skos:hiddenLabel`: a known misspelling, a legacy name)
/// are matched exactly as an alternative label is and are never what an item
/// is called.
#[test]
fn a_hidden_label_matches_like_an_alternative_one_and_is_never_the_display_label() {
    let pref = LabelKind::Preferred;
    let build = |weak: LabelKind| {
        Index::build(
            vec![
                Item::new("metals").label(pref, "Metals"),
                // The weak label is stated FIRST, before the preferred one.
                Item::new("mercury")
                    .label(weak, "hydrargyrum")
                    .label(pref, "mercury")
                    .parent("metals"),
                Item::new("silver").label(pref, "silver").parent("metals"),
                // No preferred label: an alternative and a weak one, weak first.
                Item::new("tin")
                    .label(weak, "stannum")
                    .label(LabelKind::Alternative, "tin")
                    .parent("metals"),
                // Nothing but the weak label.
                Item::new("c-lead").label(weak, "plumbum").parent("metals"),
                Item::new("under-lead")
                    .label(pref, "galena")
                    .parent("c-lead"),
            ],
            &IndexOptions::default(),
        )
    };
    let hidden = build(LabelKind::Hidden);
    let alt = build(LabelKind::Alternative);
    let p = Params::default();

    // Matching: the same outcome and the same scores as an alternative label.
    for guess in ["hydrargyrum", "hydrargirum", "stannum", "plumbum"] {
        let h = resolve(&hidden, &Guess::new(guess), &p, &all, 20);
        let a = resolve(&alt, &Guess::new(guess), &p, &all, 20);
        assert_eq!(h.status, a.status, "{guess}");
        assert_eq!(ids(&hidden, &h), ids(&alt, &a), "{guess}");
        let (ch, ca) = (h.candidates[0], a.candidates[0]);
        assert_eq!(
            (ch.score, ch.leaf, ch.lexical),
            (ca.score, ca.leaf, ca.lexical),
            "{guess}"
        );
        // ...and the candidate says which kind of label it was.
        let via = &hidden.item(ch.item).labels[ch.via.unwrap()];
        assert_eq!(via.kind, LabelKind::Hidden, "{guess}");
        assert_eq!(via.kind.as_str(), "hidden label");
    }
    let out = resolve(&hidden, &Guess::new("hydrargyrum"), &p, &all, 20);
    assert_eq!(out.status, Status::Resolved);
    assert_eq!(ids(&hidden, &out), ["mercury"]);

    // Display: preferred, else the first label that is not hidden, else the id.
    let at = |ix: &Index, id: &str| ix.position(id).unwrap();
    assert_eq!(hidden.label(at(&hidden, "mercury")), "mercury");
    assert_eq!(hidden.label(at(&hidden, "tin")), "tin");
    assert_eq!(
        hidden.label(at(&hidden, "c-lead")),
        "c-lead",
        "only hidden labels: shown by id"
    );
    // (An alternative label in the same position IS a display fallback.)
    assert_eq!(alt.label(at(&alt, "tin")), "stannum");
    assert_eq!(alt.label(at(&alt, "c-lead")), "plumbum");
    // ...including where an item is shown as CONTEXT of another: its path.
    let under = at(&hidden, "under-lead");
    for path in hidden.paths(under, 8) {
        let shown = hidden.render(&path);
        assert!(!shown.contains("plumbum"), "{shown}");
        assert!(shown.contains("c-lead"), "{shown}");
    }
    // No display label of any item is one of the hidden strings.
    for i in 0..hidden.len() {
        assert!(
            !["hydrargyrum", "stannum", "plumbum"].contains(&hidden.label(i)),
            "{}",
            hidden.label(i)
        );
    }
}

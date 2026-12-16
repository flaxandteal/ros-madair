// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the head's languages mean for matching by spelling.
//!
//! The tokeniser folds case and accents and stems nothing, so a name is found
//! by the form it was stored in. In a language whose words change form in a
//! sentence (Irish: `Brannoc`, `a Bhrannoic`, `teach Bhrannoic`, `i mBaile`),
//! the form a caller writes is often not that form. This module does NOT
//! lemmatise or undo mutations. It does three smaller things:
//!
//! - **the base-form hint**: it decides, from the languages the head's labels
//!   and strings are tagged with ([`Profile`]), whether to ask the calling
//!   model to send the dictionary form of a name beside the form it wrote
//!   ([`hint_languages`], [`instructions`], the `*_NOTE` constants);
//! - **articles**: a leading Irish article is set aside when two names are
//!   compared word for word, as an English one already was ([`article_lead`],
//!   [`without_article`]); only where the language is known to be Irish;
//! - **accents**: when accent folding makes two different stored names equal,
//!   a guess written WITH accents prefers the name written the same way
//!   ([`accent_pick`]).
//!
//! **Where the languages come from.** The manifest records none. The label
//! store (`concept_labels.parquet`) has a `lang` column, read grouped. A
//! string value is stored in its tile as `{"<lang>": {"value": …}}`, so the
//! tags of a small sample of tiles (a few per string field) are counted at
//! first use and kept for the session. Record display names carry no tag at
//! all: they are taken to be in the languages of the head's strings.

use std::collections::BTreeMap;

use ros_madair_handlers::text::tokenize;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

/// `--base-form-hint`: whether the hint is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HintMode {
    /// Shown when the head's languages call for it ([`hint_languages`]).
    #[default]
    Auto,
    On,
    Off,
}

impl HintMode {
    pub fn parse(text: &str) -> Result<HintMode, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Ok(HintMode::Auto),
            "on" | "1" | "true" | "yes" => Ok(HintMode::On),
            "off" | "0" | "false" | "no" => Ok(HintMode::Off),
            other => Err(format!(
                "--base-form-hint: '{other}' is not one of on, off, auto"
            )),
        }
    }
}

/// The language tags a head's labels and strings carry, with counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// Label rows per tag, from the label store (all of them).
    pub labels: BTreeMap<String, u64>,
    /// Tagged string values per tag, in the SAMPLE of tiles looked at.
    pub strings: BTreeMap<String, u64>,
    /// String fields the sample covered, and those it left out (over the cap).
    pub fields_sampled: usize,
    pub fields_skipped: usize,
}

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.strings.is_empty()
    }

    /// Whether any label or sampled string is tagged with `primary` (`ga`
    /// matches `ga` and `ga-IE`).
    pub fn has(&self, primary: &str) -> bool {
        self.labels
            .keys()
            .chain(self.strings.keys())
            .any(|t| primary_of(t) == primary)
    }

    pub fn to_json(&self) -> Value {
        json!({"labels": self.labels, "text_sample": self.strings})
    }
}

/// The primary subtag, lowercased: `ga-IE` → `ga`.
pub fn primary_of(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Languages for which the hint is NOT given: those where the form of a name
/// in running text is, near enough, the form it is stored in.
///
/// - `en`: measured. The earlier blind runs were in English and names resolved
///   as written; what English does inflect (plural `s`, possessive `'s`) the
///   resolver's light stem and tokeniser already absorb.
/// - `zh`, `vi`, `th`: isolating languages with no inflection of a word at all
///   (their other problem, word segmentation, a base form does not help).
///
/// Every other language gets the hint. That is deliberate: asking for a
/// dictionary form costs one extra string where it was not needed, while not
/// asking costs a miss where it was, and most languages inflect nouns or names
/// at least a little.
pub const NO_HINT: [&str; 4] = ["en", "zh", "vi", "th"];

/// The least share of the tagged labels, or of the tagged sampled strings, a
/// language must have to turn the hint on: a head with one stray foreign
/// label is not a head in that language.
pub const HINT_SHARE: f64 = 0.10;

/// The languages that call for the hint, most used first: those outside
/// [`NO_HINT`] holding at least [`HINT_SHARE`] of the tagged labels or of the
/// tagged sampled strings. Empty = no hint (also when nothing is tagged: an
/// unknown language is not assumed to inflect).
pub fn hint_languages(profile: &Profile) -> Vec<String> {
    let mut found: BTreeMap<String, f64> = BTreeMap::new();
    for counts in [&profile.labels, &profile.strings] {
        let total: u64 = counts.values().sum();
        if total == 0 {
            continue;
        }
        let mut by_primary: BTreeMap<String, u64> = BTreeMap::new();
        for (tag, n) in counts {
            *by_primary.entry(primary_of(tag)).or_default() += n;
        }
        for (lang, n) in by_primary {
            let share = n as f64 / total as f64;
            if !lang.is_empty() && !NO_HINT.contains(&lang.as_str()) && share >= HINT_SHARE {
                let best = found.entry(lang).or_default();
                *best = best.max(share);
            }
        }
    }
    let mut out: Vec<(String, f64)> = found.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.into_iter().map(|(l, _)| l).collect()
}

/// Languages with initial mutations: only they are told "no initial mutation".
const MUTATING: [&str; 6] = ["ga", "gd", "gv", "cy", "br", "kw"];

fn language_name(tag: &str) -> String {
    match tag {
        "ga" => "Irish".into(),
        "gd" => "Scottish Gaelic".into(),
        "gv" => "Manx".into(),
        "cy" => "Welsh".into(),
        "br" => "Breton".into(),
        "kw" => "Cornish".into(),
        other => format!("'{other}'"),
    }
}

/// What the server instructions add when the hint is on. `languages` as
/// [`hint_languages`] gives them (empty when the flag forced the hint on: the
/// wording then names no language).
pub fn instructions(languages: &[String]) -> String {
    let named = match languages {
        [] => "a language".to_string(),
        list => list
            .iter()
            .map(|l| language_name(l))
            .collect::<Vec<_>>()
            .join(" and "),
    };
    let mutating = languages.iter().any(|l| MUTATING.contains(&l.as_str()));
    let (form, example) = if mutating {
        (
            "nominative singular, no initial mutation, standard spelling if you used a dialect form",
            " ({\"guess\": [\"leabhair\", \"leabhar\"]}, `find` {\"name\": [\"Sheáin Mhóir\", \"Seán Mór\"]}, {\"text\": {\"query\": [\"mbád\", \"bád\"]}})",
        )
    } else {
        (
            "nominative singular, standard spelling if you used a dialect form",
            "",
        )
    };
    format!(
        "\nNames and text here are in {named}, where a word changes form inside a sentence, and matching is by \
spelling. So wherever you give a name or search words (a guess, `find` \"name\", a text query), send a list: the \
words as written, then their dictionary form ({form}){example}. The best match is used and the answer says \
which. `scene` \"about\" takes one name per record: give the dictionary form."
    )
}

/// Appended to the `find` tool description.
pub const FIND_NOTE: &str = " Words here inflect: give \"name\" as [as written, dictionary form].";
/// Appended to the `query` tool description.
pub const QUERY_NOTE: &str =
    " Words here inflect: give a guess or a text query as [as written, dictionary form].";
/// Appended to the description of `scene` \"about\".
pub const SCENE_NOTE: &str = " Names in dictionary form.";
/// Added to an answer that matched nothing (or nothing by name).
pub const UNMATCHED_NOTE: &str =
    "matching is by spelling: if you gave an inflected or mutated form, send its \
dictionary form as well, as a list [as written, dictionary form].";

// ---------------------------------------------------------------- articles

/// How many leading tokens of `tokens` (folded, as [`tokenize`] gives them)
/// are an article or demonstrative: English `the`, `a`, `an`, `that`, `this`;
/// and with `irish`, `an` / `na` and the hyphenated prefix they put on the
/// next word (`an t-uisce`, `na h-oíche`, `na n-éan` tokenise as `an`, `t`,
/// `uisce`). 0 when the text is nothing but such words.
///
/// A prefix written without a hyphen (`an tSráid`, `na hÉireann`) is part of
/// the word and is left alone: removing it would be undoing a mutation.
pub fn article_lead(tokens: &[String], irish: bool) -> usize {
    let mut lead = 0;
    while lead < tokens.len() {
        let t = tokens[lead].as_str();
        if matches!(t, "the" | "a" | "an" | "that" | "this") || (irish && t == "na") {
            lead += 1;
            if irish
                && matches!(t, "an" | "na")
                && lead + 1 < tokens.len()
                && matches!(tokens[lead].as_str(), "t" | "h" | "n")
            {
                lead += 1;
            }
        } else {
            break;
        }
    }
    if lead == tokens.len() {
        0
    } else {
        lead
    }
}

/// `label` without a leading Irish article, when it has one and something
/// follows: `An Eascann Órga` → `Eascann Órga`, `an t-uisce` → `uisce`.
/// `None` when there is nothing to remove.
pub fn without_article(label: &str) -> Option<String> {
    let mut words = label.split_whitespace();
    let first = words.next()?;
    if !matches!(first.to_lowercase().as_str(), "an" | "na") {
        return None;
    }
    let mut rest: Vec<&str> = words.collect();
    let head = rest.first_mut()?;
    for prefix in ["t-", "h-", "n-", "T-", "H-", "N-"] {
        if let Some(bare) = head.strip_prefix(prefix).filter(|b| !b.is_empty()) {
            *head = bare;
            break;
        }
    }
    Some(rest.join(" "))
}

// ----------------------------------------------------------------- accents

/// The tokens of `text` with case folded and accents KEPT (NFC), split as the
/// tokeniser splits. Not the index's tokens: only for telling apart two names
/// the tokeniser makes equal.
fn accented_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.nfc() {
        if c.is_alphanumeric() {
            cur.extend(c.to_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `text` as compared when accents count: its accent-keeping tokens, a
/// leading article aside (as [`article_lead`]).
pub fn accented_key(text: &str, irish: bool) -> String {
    let tokens = accented_tokens(text);
    let lead = article_lead(&tokens, irish);
    tokens[lead..].join(" ")
}

/// Whether `text` carries an accent the tokeniser folds away.
pub fn has_folded_accent(text: &str) -> bool {
    accented_tokens(text).join(" ") != tokenize(text).join(" ")
}

fn folded_key(text: &str, irish: bool) -> String {
    let tokens = tokenize(text);
    let lead = article_lead(&tokens, irish);
    tokens[lead..].join(" ")
}

/// Among candidates that are ALL the SAME guessed name once accents are
/// folded, the one written as that name is written, accents included.
///
/// `names` are the guess's alternatives; `candidates` gives, per candidate,
/// the stored texts it may have been matched on. A name chooses only when it
/// carries an accent (a guess without accents does not choose: `Sean` may be
/// either `Sean` or `Seán`), when EVERY candidate has a text equal to it with
/// accents folded (candidates reached through different alternative names are
/// different readings, not spellings of one name, and stay a choice), and when
/// exactly one candidate has a text equal to it with accents kept. Returns
/// that candidate's index.
pub fn accent_pick<S: AsRef<str>>(
    names: &[String],
    candidates: &[Vec<S>],
    irish: bool,
) -> Option<usize> {
    for name in names.iter().filter(|n| has_folded_accent(n)) {
        let (folded, accented) = (folded_key(name, irish), accented_key(name, irish));
        if folded.is_empty() {
            continue;
        }
        let same_name = |texts: &Vec<S>| {
            texts
                .iter()
                .any(|t| folded_key(t.as_ref(), irish) == folded)
        };
        if !candidates.iter().all(same_name) {
            continue;
        }
        let written: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, texts)| {
                texts
                    .iter()
                    .any(|t| accented_key(t.as_ref(), irish) == accented)
            })
            .map(|(i, _)| i)
            .collect();
        if let [only] = written[..] {
            return Some(only);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(labels: &[(&str, u64)], strings: &[(&str, u64)]) -> Profile {
        Profile {
            labels: labels.iter().map(|(l, n)| (l.to_string(), *n)).collect(),
            strings: strings.iter().map(|(l, n)| (l.to_string(), *n)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_hint_is_for_languages_outside_the_list_with_a_real_share() {
        assert!(hint_languages(&profile(&[("en", 40)], &[("en", 90)])).is_empty());
        assert!(
            hint_languages(&Profile::default()).is_empty(),
            "nothing tagged: no hint"
        );
        assert_eq!(
            hint_languages(&profile(&[("ga", 14)], &[("ga", 30)])),
            vec!["ga"]
        );
        // A regional tag counts under its primary language.
        assert_eq!(
            hint_languages(&profile(&[("ga-IE", 3), ("en-GB", 3)], &[])),
            vec!["ga"]
        );
        // One stray label in forty is not a head in that language…
        assert!(hint_languages(&profile(&[("en", 39), ("ga", 1)], &[("en", 50)])).is_empty());
        // …but the strings alone can be: labels English, text Irish.
        assert_eq!(
            hint_languages(&profile(&[("en", 40)], &[("ga", 20), ("en", 5)])),
            vec!["ga"]
        );
        // Most used first.
        assert_eq!(
            hint_languages(&profile(&[("de", 10), ("ga", 30)], &[])),
            vec!["ga", "de"]
        );
        assert!(hint_languages(&profile(&[("zh", 10), ("vi", 3), ("th", 2)], &[])).is_empty());
    }

    #[test]
    fn hint_mode_parses() {
        assert_eq!(HintMode::parse("on"), Ok(HintMode::On));
        assert_eq!(HintMode::parse("OFF"), Ok(HintMode::Off));
        assert_eq!(HintMode::parse("auto"), Ok(HintMode::Auto));
        assert!(HintMode::parse("maybe").is_err());
    }

    #[test]
    fn the_instructions_name_the_language_and_mention_mutation_only_where_there_is_one() {
        let ga = instructions(&["ga".into()]);
        assert!(
            ga.contains("Irish")
                && ga.contains("no initial mutation")
                && ga.contains("[\"leabhair\", \"leabhar\"]")
        );
        let de = instructions(&["de".into()]);
        assert!(
            de.contains("'de'") && de.contains("nominative singular") && !de.contains("mutation")
        );
        assert!(instructions(&[]).contains("a language"));
        // Small: this is paid on every session of such a head.
        assert!(ga.len() < 700, "{} bytes", ga.len());
    }

    fn toks(s: &str) -> Vec<String> {
        tokenize(s)
    }

    #[test]
    fn irish_articles_lead_only_when_the_language_is_irish() {
        assert_eq!(article_lead(&toks("The Gilded Eel"), false), 1);
        assert_eq!(
            article_lead(&toks("An Eascann Órga"), false),
            1,
            "'an' is English too"
        );
        assert_eq!(article_lead(&toks("Na Farantóirí"), false), 0);
        assert_eq!(article_lead(&toks("Na Farantóirí"), true), 1);
        assert_eq!(article_lead(&toks("an t-uisce"), true), 2);
        assert_eq!(article_lead(&toks("na h-oíche"), true), 2);
        assert_eq!(article_lead(&toks("na n-éan"), true), 2);
        // Without the hyphen the prefix is part of the word: not touched.
        assert_eq!(article_lead(&toks("an tSráid"), true), 1);
        assert_eq!(toks("an tSráid")[1], "tsraid");
        // Nothing but articles: all kept.
        assert_eq!(article_lead(&toks("an"), true), 0);
        assert_eq!(article_lead(&toks("na"), true), 0);
        // A one-letter word after an English article is a word.
        assert_eq!(article_lead(&toks("the T junction"), false), 1);
    }

    #[test]
    fn without_article_strips_the_article_and_a_hyphenated_prefix() {
        assert_eq!(
            without_article("An Eascann Órga").as_deref(),
            Some("Eascann Órga")
        );
        assert_eq!(
            without_article("Na Farantóirí").as_deref(),
            Some("Farantóirí")
        );
        assert_eq!(without_article("an t-uisce").as_deref(), Some("uisce"));
        assert_eq!(without_article("an tSráid").as_deref(), Some("tSráid"));
        assert_eq!(without_article("Gabha"), None);
        assert_eq!(without_article("An"), None);
    }

    #[test]
    fn an_accented_guess_picks_the_name_written_the_same_way() {
        let both = vec![vec!["Sean"], vec!["Seán"]];
        assert_eq!(accent_pick(&["Seán".into()], &both, true), Some(1));
        // Without an accent the guess does not choose.
        assert_eq!(accent_pick(&["Sean".into()], &both, true), None);
        // Decomposed input is the same name.
        assert_eq!(accent_pick(&["Sea\u{301}n".into()], &both, true), Some(1));
        // Case and a leading article aside.
        assert_eq!(
            accent_pick(&["an BÁD".into()], &[vec!["Bad"], vec!["An Bád"]], true),
            Some(1)
        );
        // Neither, or both, written that way: no choice.
        assert_eq!(
            accent_pick(&["Seán".into()], &[vec!["Sean"], vec!["Seàn"]], true),
            None
        );
        assert_eq!(
            accent_pick(&["Seán".into()], &[vec!["Seán"], vec!["seán"]], true),
            None
        );
        // An alias counts as well as the name.
        assert_eq!(
            accent_pick(
                &["Órla".into()],
                &[vec!["Orla"], vec!["Nuala", "Órla"]],
                true
            ),
            Some(1)
        );
        assert!(has_folded_accent("Seán") && !has_folded_accent("Sean"));
        // Two alternative names that are two different records: not spellings
        // of one name, so nothing is chosen (found in a blind run: the inn
        // "An Eascann Órga" and a person known as "an Eascann").
        assert_eq!(
            accent_pick(
                &["Eascann Órga".into(), "Eascann".into()],
                &[vec!["An Eascann Órga"], vec!["an Eascann"]],
                true
            ),
            None
        );
    }
}

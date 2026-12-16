// SPDX-License-Identifier: AGPL-3.0-or-later
//! Matching a caller's short form of an ontology term against the full IRI a
//! model stores.
//!
//! Models store `http://www.cidoc-crm.org/cidoc-crm/E53_Place` or
//! `https://schema.org/name`; a caller writes whichever of these it remembers,
//! in any letter case:
//!
//! | form | example |
//! |---|---|
//! | the full IRI | `http://www.cidoc-crm.org/cidoc-crm/E53_Place` |
//! | the local name | `E53_Place`, `name` |
//! | a prefixed name | `crm:E53_Place`, `schema:name` |
//! | the bare code | `E53`, `P45` |
//! | the label without its code | `Place`, `consists of` |
//!
//! Nothing is inferred (no sub-class reasoning, no namespace assumed), and a
//! short form can match two different IRIs; [`distinct_matches`] returns all of
//! them so a caller can report that instead of picking one.

use crate::text::surface_tokens;

/// The part of an IRI after its last `/` or `#` (the whole string if neither).
pub fn local_name(iri: &str) -> &str {
    let trimmed = iri.trim_end_matches(['/', '#']);
    trimmed
        .rfind(['/', '#'])
        .map(|i| &trimmed[i + 1..])
        .unwrap_or(trimmed)
}

/// The namespace part of an IRI (everything before [`local_name`]).
fn namespace(iri: &str) -> &str {
    let local = local_name(iri);
    let trimmed = iri.trim_end_matches(['/', '#']);
    &trimmed[..trimmed.len() - local.len()]
}

/// A local name as a readable label: `E53_Place` is `E53 Place`.
pub fn readable(iri: &str) -> String {
    local_name(iri).replace('_', " ")
}

/// The labels a term can be matched by NAME under: the readable local name
/// (`E53 Place`), and, when it starts with a code, the code alone (`E53`) and
/// the label without it (`Place`).
pub fn label_forms(iri: &str) -> Vec<String> {
    let full = readable(iri);
    let tokens = surface_tokens(local_name(iri));
    let mut out = vec![full.clone()];
    if tokens.len() > 1 && is_code(&tokens[0]) {
        if let Some((code, rest)) = full.split_once(' ') {
            out.push(code.to_string());
            out.push(rest.to_string());
        }
    }
    out
}

/// Whether a token is an ontology code such as `e53`, `p45`, `p140i`.
fn is_code(token: &str) -> bool {
    let letters = token
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .count();
    let rest = &token[letters..];
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    let tail = &rest[digits..];
    (1..=2).contains(&letters)
        && digits >= 1
        && tail.chars().count() <= 1
        && tail.chars().all(|c| c.is_ascii_alphabetic())
}

/// Namespace fragments for prefixes that are not a substring of their namespace.
const PREFIXES: [(&str, &str); 8] = [
    ("crm", "cidoc-crm"),
    ("ecrm", "erlangen-crm"),
    ("rdfs", "rdf-schema"),
    ("rdf", "22-rdf-syntax-ns"),
    ("dcterms", "purl.org/dc/terms"),
    ("dct", "purl.org/dc/terms"),
    ("dc", "purl.org/dc/"),
    ("la", "linked.art"),
];

/// Whether `given` (any of the forms in the module docs) names the stored IRI.
pub fn term_matches(given: &str, stored: &str) -> bool {
    let given = given.trim();
    if given.is_empty() || stored.is_empty() {
        return false;
    }
    if given.eq_ignore_ascii_case(stored) {
        return true;
    }
    if given.contains("://") {
        // A full IRI matches only itself (give or take a trailing separator).
        return given
            .trim_end_matches(['/', '#'])
            .eq_ignore_ascii_case(stored.trim_end_matches(['/', '#']));
    }
    let short = match given.split_once(':') {
        Some((prefix, local)) => {
            let prefix = prefix.trim().to_lowercase();
            let ns = namespace(stored).to_lowercase();
            let known = PREFIXES
                .iter()
                .any(|(p, fragment)| *p == prefix && ns.contains(fragment));
            if !(known || ns.contains(&prefix)) {
                return false;
            }
            local
        }
        None => given,
    };
    let want = surface_tokens(short);
    let have = surface_tokens(local_name(stored));
    if want.is_empty() || have.is_empty() {
        return false;
    }
    if want == have {
        return true;
    }
    if is_code(&have[0]) {
        // The bare code, or the label without its code.
        (want.len() == 1 && want[0] == have[0]) || (have.len() > 1 && want[..] == have[1..])
    } else {
        false
    }
}

/// The distinct IRIs among `stored` that `given` names, in first-seen order.
/// More than one means the short form is ambiguous among these candidates.
pub fn distinct_matches<'a>(
    given: &str,
    stored: impl IntoIterator<Item = &'a str>,
) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for s in stored {
        if term_matches(given, s) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: &str = "http://www.cidoc-crm.org/cidoc-crm/E53_Place";
    const CONSISTS: &str = "http://www.cidoc-crm.org/cidoc-crm/P45_consists_of";
    const SCHEMA_NAME: &str = "https://schema.org/name";
    const FOAF_NAME: &str = "http://xmlns.com/foaf/0.1/name";
    const HASH: &str = "http://example.org/onto#has_type";

    #[test]
    fn every_documented_form_matches() {
        for form in [
            PLACE,
            "E53_Place",
            "e53_place",
            "crm:E53_Place",
            "E53",
            "e53",
            "Place",
            "place",
            "E53 Place",
        ] {
            assert!(term_matches(form, PLACE), "{form}");
        }
        for form in [
            "P45_consists_of",
            "P45",
            "consists of",
            "crm:P45_consists_of",
            "Consists Of",
        ] {
            assert!(term_matches(form, CONSISTS), "{form}");
        }
        for form in ["name", "schema:name", "Name", SCHEMA_NAME] {
            assert!(term_matches(form, SCHEMA_NAME), "{form}");
        }
        assert!(term_matches("has type", HASH) && term_matches("hasType", HASH));
    }

    #[test]
    fn near_misses_do_not_match() {
        assert!(!term_matches("E5", PLACE));
        assert!(!term_matches("E54", PLACE));
        assert!(!term_matches("Places of worship", PLACE));
        assert!(
            !term_matches("schema:E53_Place", PLACE),
            "a prefix of another namespace"
        );
        assert!(
            !term_matches("http://example.org/E53_Place", PLACE),
            "a full IRI is exact"
        );
        assert!(!term_matches("", PLACE));
        assert!(!term_matches("consists", CONSISTS));
    }

    #[test]
    fn a_short_form_can_match_two_iris_and_a_prefix_separates_them() {
        let stored = [SCHEMA_NAME, FOAF_NAME, SCHEMA_NAME, PLACE];
        assert_eq!(
            distinct_matches("name", stored),
            vec![SCHEMA_NAME, FOAF_NAME]
        );
        assert_eq!(distinct_matches("schema:name", stored), vec![SCHEMA_NAME]);
        assert_eq!(distinct_matches("foaf:name", stored), vec![FOAF_NAME]);
    }

    #[test]
    fn local_names_and_labels() {
        assert_eq!(local_name(PLACE), "E53_Place");
        assert_eq!(local_name(HASH), "has_type");
        assert_eq!(local_name("plain"), "plain");
        assert_eq!(readable(CONSISTS), "P45 consists of");
        assert_eq!(
            label_forms(CONSISTS),
            ["P45 consists of", "P45", "consists of"]
        );
        assert_eq!(label_forms(SCHEMA_NAME), ["name"]);
    }
}

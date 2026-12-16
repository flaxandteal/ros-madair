// SPDX-License-Identifier: AGPL-3.0-or-later
//! Text normalisation for matching a guess against labels.
//!
//! The token stream is the text index's own ([`ros_madair_handlers::text::tokenize`]:
//! NFKD, Latin diacritics dropped, lowercased, split on non-alphanumerics), so
//! a guess and a search term fold the same way. On top of it, and only here:
//!
//! - a camelCase boundary splits (`ConstructionPhase` is two tokens), because
//!   schema names are written that way;
//! - a light plural stem ([`stem`]): a trailing `s` is dropped from a token of
//!   more than three characters that does not end `ss`;
//! - an English stop list ([`is_stop`]), used only to decide which words of a
//!   flat guess are content;
//! - character trigrams and optimal-string-alignment distance for misspellings.
//!
//! These are the term-resolution spike's rules (`bench/terms/termlib.py`), kept
//! as measured. They assume English plurals; see the design note for what that
//! costs other languages.

use std::collections::HashSet;

use ros_madair_handlers::text::tokenize;

const STOP: &str = "a an the of and or for to in on at by with from as is are was were be been it its that this \
these those which who whom what when where how why used use using made make such into over under than then \
there their his her our your my not no so very can could would should may might also only any some each \
other between before after during about against through while one two something someone thing";

/// Whether `token` (already normalised and stemmed) is a stop word.
pub fn is_stop(token: &str) -> bool {
    STOP.split_ascii_whitespace().any(|s| s == token)
}

/// Insert a space at each lowercase-or-digit → uppercase boundary.
fn split_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if let Some(p) = prev {
            if (p.is_lowercase() || p.is_ascii_digit()) && c.is_uppercase() {
                out.push(' ');
            }
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// The normalised tokens of `s`, unstemmed (the "surface" forms).
pub fn surface_tokens(s: &str) -> Vec<String> {
    tokenize(&split_camel(s))
}

/// `s` normalised: its surface tokens joined by single spaces.
pub fn norm(s: &str) -> String {
    surface_tokens(s).join(" ")
}

/// The light plural stem of one token.
pub fn stem(token: &str) -> &str {
    if token.chars().count() > 3 && token.ends_with('s') && !token.ends_with("ss") {
        &token[..token.len() - 1]
    } else {
        token
    }
}

/// The stemmed tokens of `s`, in order, repeats kept.
pub fn toks(s: &str) -> Vec<String> {
    surface_tokens(s)
        .iter()
        .map(|t| stem(t).to_string())
        .collect()
}

/// `(surface, stem)` for every token of `s`.
pub fn pairs(s: &str) -> Vec<(String, String)> {
    surface_tokens(s)
        .into_iter()
        .map(|t| {
            let st = stem(&t).to_string();
            (t, st)
        })
        .collect()
}

/// The tokens that are not stop words.
pub fn content(tokens: &[String]) -> Vec<String> {
    tokens.iter().filter(|t| !is_stop(t)).cloned().collect()
}

/// The character trigrams of `" " + norm(s) + " "`.
pub fn trigrams(s: &str) -> HashSet<[char; 3]> {
    let padded: Vec<char> = std::iter::once(' ')
        .chain(norm(s).chars())
        .chain(std::iter::once(' '))
        .collect();
    padded.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

/// Optimal-string-alignment distance: Levenshtein plus adjacent transposition.
pub fn osa(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut p2: Vec<usize> = Vec::new();
    let mut p1: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![0usize; b.len() + 1];
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (p1[j] + 1).min(cur[j - 1] + 1).min(p1[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cur[j] = cur[j].min(p2[j - 2] + 1);
            }
        }
        p2 = std::mem::replace(&mut p1, cur);
    }
    p1[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_folds_case_diacritics_camel_and_punctuation() {
        assert_eq!(norm("Aonach Mór"), "aonach mor");
        assert_eq!(norm("ConstructionPhase"), "construction phase");
        assert_eq!(norm("fool's gold"), "fool s gold");
        assert_eq!(norm("P45_consists_of"), "p45 consists of");
        assert_eq!(norm("  "), "");
    }

    #[test]
    fn stem_drops_a_plural_s_only() {
        assert_eq!(stem("metals"), "metal");
        assert_eq!(stem("glass"), "glass");
        assert_eq!(stem("gas"), "gas");
        assert_eq!(stem("colours"), "colour");
        // Crude on purpose (the spike's rule): both sides of a comparison are
        // stemmed alike, so "precious" losing its s costs nothing.
        assert_eq!(toks("Precious Metals"), vec!["preciou", "metal"]);
    }

    #[test]
    fn stop_words_and_content() {
        assert!(is_stop("the") && is_stop("of") && !is_stop("gold"));
        assert_eq!(
            content(&toks("colour of plastic")),
            vec!["colour", "plastic"]
        );
    }

    #[test]
    fn osa_counts_a_transposition_once() {
        assert_eq!(osa("obsidian", "obsidian"), 0);
        assert_eq!(osa("obsidian", "obsidain"), 1);
        assert_eq!(osa("slate", "plate"), 1);
        assert_eq!(osa("", "abc"), 3);
    }

    #[test]
    fn trigrams_are_padded() {
        let t = trigrams("ab");
        assert!(t.contains(&[' ', 'a', 'b']) && t.contains(&['a', 'b', ' ']));
        assert_eq!(t.len(), 2);
        assert!(trigrams("").is_empty());
    }
}

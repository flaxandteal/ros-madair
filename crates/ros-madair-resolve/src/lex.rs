// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lexical similarity of a query against a fixed list of strings.
//!
//! ```text
//! score = 1.0                       on equality after normalising and stemming
//!       = 0.9 · max(token F1, trigram Dice, 1 − edit distance / length)   otherwise
//! ```
//!
//! Edit distance (optimal string alignment) is only computed for strings the
//! trigram test already finds close (Dice ≥ 0.3) and whose length is within
//! three characters. A string that shares neither a token nor a trigram with
//! the query scores 0 and is never visited: both tests run off inverted lists.

use std::collections::{HashMap, HashSet};

use crate::text::{content, norm, osa, toks, trigrams};

/// The inverted lists over one set of strings.
pub struct Lex {
    /// `norm(s)` per string.
    surface: Vec<String>,
    /// Stemmed tokens joined by spaces, per string (the equality key).
    stemmed: Vec<String>,
    /// Distinct stemmed tokens per string.
    tokens: Vec<HashSet<String>>,
    token_count: Vec<f32>,
    gram_count: Vec<f32>,
    by_token: HashMap<String, Vec<u32>>,
    by_gram: HashMap<[char; 3], Vec<u32>>,
}

impl Lex {
    pub fn new<S: AsRef<str>>(strings: &[S]) -> Self {
        let n = strings.len();
        let mut lex = Lex {
            surface: Vec::with_capacity(n),
            stemmed: Vec::with_capacity(n),
            tokens: Vec::with_capacity(n),
            token_count: Vec::with_capacity(n),
            gram_count: Vec::with_capacity(n),
            by_token: HashMap::new(),
            by_gram: HashMap::new(),
        };
        for (i, s) in strings.iter().enumerate() {
            let s = s.as_ref();
            let stemmed = toks(s);
            let set: HashSet<String> = stemmed.iter().cloned().collect();
            for t in &set {
                lex.by_token.entry(t.clone()).or_default().push(i as u32);
            }
            let grams = trigrams(s);
            for g in &grams {
                lex.by_gram.entry(*g).or_default().push(i as u32);
            }
            lex.token_count.push(set.len().max(1) as f32);
            lex.gram_count.push(grams.len().max(1) as f32);
            lex.surface.push(norm(s));
            lex.stemmed.push(stemmed.join(" "));
            lex.tokens.push(set);
        }
        lex
    }

    pub fn len(&self) -> usize {
        self.surface.len()
    }

    pub fn is_empty(&self) -> bool {
        self.surface.is_empty()
    }

    /// Whether string `j` contains the stemmed token `stem`.
    pub fn has_token(&self, j: usize, stem: &str) -> bool {
        self.tokens[j].contains(stem)
    }

    /// The strings containing at least one of `stems`, ascending.
    pub fn sharing_any<'a>(&self, stems: impl IntoIterator<Item = &'a str>) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        for s in stems {
            if let Some(list) = self.by_token.get(s) {
                out.extend_from_slice(list);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Per string: how many of `stems` (distinct) it contains.
    fn token_overlap(&self, stems: &HashSet<String>) -> Vec<f32> {
        let mut o = vec![0f32; self.len()];
        for t in stems {
            if let Some(list) = self.by_token.get(t) {
                for &j in list {
                    o[j as usize] += 1.0;
                }
            }
        }
        o
    }

    /// The share of the query's content tokens found in each string (the
    /// containment evidence used for hierarchy context). A query made only of
    /// stop words is taken whole.
    pub fn contain(&self, q: &str) -> Vec<f32> {
        let all = toks(q);
        let mut qt: HashSet<String> = content(&all).into_iter().collect();
        if qt.is_empty() {
            qt = all.into_iter().collect();
        }
        let denom = qt.len().max(1) as f32;
        let mut o = self.token_overlap(&qt);
        for v in &mut o {
            *v /= denom;
        }
        o
    }

    /// The similarity of `q` to every string (see the module docs).
    pub fn score(&self, q: &str) -> Vec<f32> {
        let n = self.len();
        let q_stemmed = toks(q);
        if q_stemmed.is_empty() {
            return vec![0.0; n];
        }
        let qt: HashSet<String> = q_stemmed.iter().cloned().collect();
        let qg = trigrams(q);
        let mut s = self.token_overlap(&qt);
        let qt_len = qt.len() as f32;
        for (j, v) in s.iter_mut().enumerate() {
            if *v > 0.0 {
                *v = 2.0 * *v / (qt_len + self.token_count[j]);
            }
        }
        let mut shared = vec![0f32; n];
        let mut touched: Vec<u32> = Vec::new();
        for g in &qg {
            if let Some(list) = self.by_gram.get(g) {
                for &j in list {
                    if shared[j as usize] == 0.0 {
                        touched.push(j);
                    }
                    shared[j as usize] += 1.0;
                }
            }
        }
        let qn = norm(q);
        let qn_len = qn.chars().count();
        let qg_len = qg.len() as f32;
        for &j in &touched {
            let j = j as usize;
            let dice = 2.0 * shared[j] / (qg_len + self.gram_count[j]);
            if dice > s[j] {
                s[j] = dice;
            }
            if dice >= 0.3 {
                let b = &self.surface[j];
                let b_len = b.chars().count();
                if b_len.abs_diff(qn_len) <= 3 {
                    let longest = b_len.max(qn_len).max(1) as f32;
                    let edit = 1.0 - osa(&qn, b) as f32 / longest;
                    if edit > s[j] {
                        s[j] = edit;
                    }
                }
            }
        }
        for v in &mut s {
            *v *= 0.9;
        }
        let key = q_stemmed.join(" ");
        for (j, st) in self.stemmed.iter().enumerate() {
            if *st == key {
                s[j] = 1.0;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex() -> Lex {
        Lex::new(&["gold", "gold alloy", "precious metal", "obsidian", "Metals"])
    }

    #[test]
    fn equality_is_one_and_ignores_case_and_plural() {
        let l = lex();
        assert_eq!(l.score("Gold")[0], 1.0);
        assert_eq!(l.score("metal")[4], 1.0);
        assert_eq!(l.score("metals")[4], 1.0);
    }

    #[test]
    fn a_shared_token_scores_f1_times_point_nine() {
        let l = lex();
        // "gold" vs "gold alloy": F1 = 2·1/(1+2) = 0.667 → 0.6.
        assert!((l.score("gold")[1] - 0.6).abs() < 1e-6);
        // nothing shared
        assert_eq!(l.score("gold")[2], 0.0);
    }

    #[test]
    fn a_misspelling_scores_by_edit_distance() {
        let l = lex();
        // one transposition in eight characters: 0.9 · (1 − 1/8).
        assert!((l.score("obsidain")[3] - 0.9 * 0.875).abs() < 1e-6);
    }

    #[test]
    fn contain_is_the_share_of_content_tokens() {
        let l = lex();
        assert_eq!(l.contain("the precious metal")[2], 1.0);
        assert_eq!(l.contain("precious yellow metal")[2], 2.0 / 3.0);
        assert_eq!(l.contain("gold")[2], 0.0);
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        assert!(lex().score(" ").iter().all(|v| *v == 0.0));
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
//! Okapi BM25 over scope notes: the description channel. Kept apart from the
//! name score on purpose (the spike found that mixing the two damaged both).

use std::collections::{HashMap, HashSet};

use crate::text::{content, toks};

pub struct Bm25 {
    /// term → (document, weight).
    postings: HashMap<String, Vec<(u32, f32)>>,
    docs: usize,
}

impl Bm25 {
    pub fn new<S: AsRef<str>>(docs: &[S]) -> Self {
        Self::with(docs, 1.2, 0.75)
    }

    pub fn with<S: AsRef<str>>(docs: &[S], k1: f32, b: f32) -> Self {
        let tokens: Vec<Vec<String>> = docs.iter().map(|d| content(&toks(d.as_ref()))).collect();
        let n = docs.len();
        let mut df: HashMap<&str, u32> = HashMap::new();
        for d in &tokens {
            let distinct: HashSet<&str> = d.iter().map(String::as_str).collect();
            for t in distinct {
                *df.entry(t).or_default() += 1;
            }
        }
        let total: usize = tokens.iter().map(Vec::len).sum();
        let avg = if n == 0 {
            1.0
        } else {
            (total as f32 / n as f32).max(1.0)
        };
        let mut postings: HashMap<String, Vec<(u32, f32)>> = HashMap::new();
        for (i, d) in tokens.iter().enumerate() {
            let mut tf: HashMap<&str, u32> = HashMap::new();
            for t in d {
                *tf.entry(t.as_str()).or_default() += 1;
            }
            for (t, f) in tf {
                let dft = df[t] as f32;
                let idf = (1.0 + (n as f32 - dft + 0.5) / (dft + 0.5)).ln();
                let f = f as f32;
                let w = idf * f * (k1 + 1.0) / (f + k1 * (1.0 - b + b * d.len() as f32 / avg));
                postings
                    .entry(t.to_string())
                    .or_default()
                    .push((i as u32, w));
            }
        }
        Bm25 { postings, docs: n }
    }

    /// The score of every document for `q` (0 where no content term matches).
    pub fn score(&self, q: &str) -> Vec<f32> {
        let mut out = vec![0f32; self.docs];
        let terms: HashSet<String> = content(&toks(q)).into_iter().collect();
        for t in &terms {
            if let Some(list) = self.postings.get(t) {
                for &(d, w) in list {
                    out[d as usize] += w;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_with_the_rare_terms_wins() {
        let b = Bm25::new(&[
            "A soft yellow precious metal used for coins.",
            "A hard grey metal.",
            "A volcanic glass knapped into blades.",
        ]);
        let s = b.score("black volcanic glass for arrowheads");
        assert!(s[2] > s[0] && s[2] > s[1]);
        assert_eq!(s[1], 0.0);
        let s = b.score("the precious yellow metal");
        assert!(s[0] > s[1] && s[1] > 0.0);
    }
}

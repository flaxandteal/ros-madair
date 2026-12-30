// SPDX-License-Identifier: AGPL-3.0-or-later
//! The full-text contract shared by the emitter and every reader: the ONE
//! tokeniser, and the names the text store is written and read under.
//!
//! It lives in this crate for the same reason the grid-cell scheme does
//! ([`crate::grid_cell`] / [`crate::cells_in_box`]): the emitter tokenises the
//! text it indexes and the query compiler tokenises the text it searches for,
//! and the two must be the same function or a search silently matches nothing.
//! This crate is the one both sides already depend on and it builds for
//! `wasm32-unknown-unknown`. `ros-madair-format` re-exports the module as
//! `ros_madair_format::text`.
//!
//! # The store
//!
//! An optional per-model file `text_<graphid>.parquet` — an inverted index, one
//! POSTING per `(term, resource, field)`:
//!
//! | column | type | meaning |
//! |---|---|---|
//! | `term` | VARCHAR | a token ([`tokenize`]); the sort key |
//! | `resource_id` | VARCHAR | the resource the token occurs in |
//! | `graph_id` | VARCHAR | that resource's model (constant per file) |
//! | `nodegroup_id` | VARCHAR | the field's nodegroup, or [`DESCRIPTOR_NODEGROUP`] |
//! | `node_id` | VARCHAR | the field: a string node's id, or [`FIELD_NAME`] / [`FIELD_DESCRIPTION`] |
//! | `tf` | INTEGER | occurrences of the term in that field of that resource |
//! | `dl` | INTEGER | the field's length in tokens for that resource, over all its tiles |
//! | `tile_id` | VARCHAR | the tile the posting came from, where a resource can hold several tiles of the nodegroup (cardinality-n, or nested); NULL otherwise and for the descriptors |
//!
//! sorted by `(term, resource_id, nodegroup_id, node_id)`, so a term (or a term
//! prefix) is one contiguous run of rows and a probe prunes on the row-group
//! min/max of `term`. Where `tile_id` is set there is one posting per TILE
//! (`tf` per tile, summed by a reader; `dl` the whole field's), so a stacked
//! reader can hide one tile's words under a contributing layer; where it is
//! NULL there is one posting per field. A store written before the column
//! existed has no `tile_id` and is read as all NULL.
//!
//! The Parquet footer's key-value metadata carries [`KV_TOKENIZER`] (the id of
//! the tokeniser that built the file), [`KV_STATS`] (the corpus statistics
//! BM25 needs, see [`TextStats`]) and [`KV_FIELDS`] (which fields the file
//! indexes), so none of them needs a scan of the postings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// The id of the tokeniser [`tokenize`] implements, written into every text
/// store. A reader that implements a different id REFUSES the store (a search
/// errors, naming both ids) instead of silently matching nothing.
///
/// Bump it on ANY change to what [`tokenize`] returns for some input — including
/// a move to a `unicode-normalization` release built on newer Unicode tables, if
/// that changes a decomposition (the crate version is pinned by `Cargo.lock`).
pub const TOKENIZER_ID: &str = "rm-fold-1";

/// A token is cut to this many characters (after folding). The emitter and the
/// query both cut, so a longer word still matches on its first 64 characters.
pub const MAX_TOKEN_CHARS: usize = 64;

/// Default row-group size of a text store. Larger than the other stores' 8192
/// on purpose: the postings table has by far the most rows (one per distinct
/// term per field per resource), and at 8192 a 10M-posting store has ~1200 row
/// groups — a 1.2 MB footer, and a per-query walk over that many statistics
/// that costs more than the one row group a rare-term probe then reads
/// (measured: docs/design/text-index.md). 32768 quarters both; a probe still
/// reads one row group (~0.25 MB of postings).
pub const DEFAULT_TEXT_ROW_GROUP_SIZE: usize = 32_768;

/// File-name prefix of the text store: `text_<graphid>.parquet`.
pub const TEXT_FILE_PREFIX: &str = "text_";

/// `nodegroup_id` of a DESCRIPTOR posting (the resource's `name` /
/// `description`, which belong to the resource, not to a nodegroup).
pub const DESCRIPTOR_NODEGROUP: &str = "__descriptor";
/// `node_id` of a posting from the resource descriptor `name`.
pub const FIELD_NAME: &str = "__name";
/// `node_id` of a posting from the resource descriptor `description`.
pub const FIELD_DESCRIPTION: &str = "__description";

/// The node datatypes whose values the text index can cover: Arches' localised
/// `string` (`{"<lang>": {"value": …}}`, every language indexed), the plain
/// `non-localized-string`, and `linked-text` (stored as a `string` is, indexed as
/// [`indexed_text`] reads it). The emitter indexes only these; the compiler
/// refuses a `Text` field restriction naming a node of any other datatype.
pub fn is_text_datatype(datatype: &str) -> bool {
    matches!(datatype, "string" | "non-localized-string" | "linked-text")
}

/// Whether the text index can cover `node`: a node of a text datatype
/// ([`is_text_datatype`]) that holds data. A transient node (alizarin's `@`
/// alias, e.g. a linked-text's rendered form) is a `string` in the graph and
/// never has a value, so it is not a field.
pub fn is_text_node(node: &alizarin_core::StaticNode) -> bool {
    is_text_datatype(&node.datatype) && !node.is_transient()
}

/// One stored string of a text node, as the index reads it. A `linked-text`
/// is read as alizarin's own search form: each link as its label (else its
/// key), embeds dropped, so a link's `model/key` and an embed's path are not
/// words of the field. Any other text is read as written.
pub fn indexed_text<'a>(datatype: &str, stored: &'a str) -> std::borrow::Cow<'a, str> {
    if datatype == alizarin_linked_text_core::DATATYPE_NAME {
        std::borrow::Cow::Owned(alizarin_linked_text_core::plain_text(stored))
    } else {
        std::borrow::Cow::Borrowed(stored)
    }
}

/// Parquet key-value metadata key: the tokeniser id ([`TOKENIZER_ID`]).
pub const KV_TOKENIZER: &str = "rm.text.tokenizer";
/// Parquet key-value metadata key: the file's [`TextStats`], as JSON.
pub const KV_STATS: &str = "rm.text.stats";
/// Parquet key-value metadata key: the fields the file INDEXES, as a JSON array
/// of `node_id`s as stored in the postings ([`FIELD_NAME`] / [`FIELD_DESCRIPTION`]
/// for the descriptors). A field is listed whether or not any resource has a
/// value for it, so a reader can tell "indexed, nothing matched" from "not
/// indexed" — which the statistics cannot, since they only list fields with a
/// posting. A store without the key (written before it existed) is read as
/// indexing the descriptors and the fields its statistics list.
pub const KV_FIELDS: &str = "rm.text.fields";

/// Per-field statistics: how many resources have the field (with at least one
/// token) and the total token count over them. `len / docs` is the average
/// field length BM25 normalises by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldStats {
    pub docs: u64,
    pub len: u64,
}

/// The corpus statistics of ONE text store file, carried in its footer under
/// [`KV_STATS`]. Keys of `fields` are `node_id`s as stored in the postings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextStats {
    /// Resources with at least one posting in this file.
    pub docs: u64,
    /// Per field (`node_id`), sorted for a byte-stable encoding.
    pub fields: BTreeMap<String, FieldStats>,
}

/// Latin/Greek/Cyrillic-style DIACRITICS: the combining marks that are dropped,
/// so `ríomhaire` and `riomhaire` are one token. Only the dedicated
/// combining-diacritic blocks — NOT every combining mark: in Tamil (and the
/// other Brahmic scripts, Arabic, Hebrew, Thai, …) the combining marks are the
/// vowel signs and the virama, i.e. part of the spelling; stripping them would
/// reduce a word to its consonant skeleton and conflate unrelated words.
fn is_folded_diacritic(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F   // Combining Diacritical Marks
        | 0x1AB0..=0x1AFF // … Extended
        | 0x1DC0..=0x1DFF // … Supplement
        | 0x20D0..=0x20FF // … for Symbols
        | 0xFE20..=0xFE2F // Combining Half Marks
    )
}

/// Zero-width joiner / non-joiner: shaping hints inside a word (common in
/// Indic text). Dropped without ending the token.
fn is_ignorable(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Split `text` into search tokens. This is the tokeniser [`TOKENIZER_ID`] names:
///
/// 1. NFKD-decompose (so `é` is `e` + U+0301, `ﬁ` is `fi`, full-width forms fold);
/// 2. drop Latin-style combining diacritics (see [`is_folded_diacritic`]) and
///    zero-width (non-)joiners;
/// 3. lowercase (Unicode simple/full lowercase, locale-independent);
/// 4. a token is a maximal run of alphanumeric characters and (kept) combining
///    marks; everything else separates tokens;
/// 5. cut each token to [`MAX_TOKEN_CHARS`] characters.
///
/// No stemming and no stop words: the data is multilingual (Irish, English and
/// Tamil occur together) and neither is language-neutral. Tokens come back in
/// order of occurrence, repeats included (the emitter counts them for `tf`).
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_chars = 0usize;
    let flush = |cur: &mut String, cur_chars: &mut usize, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
        *cur_chars = 0;
    };
    for c in text.nfkd() {
        if is_folded_diacritic(c) || is_ignorable(c) {
            continue;
        }
        if c.is_alphanumeric() || is_combining_mark(c) {
            for l in c.to_lowercase() {
                // A lowercase expansion can itself carry a diacritic (`İ` → `i` +
                // U+0307 if it ever arrives un-decomposed); fold it the same way.
                if is_folded_diacritic(l) {
                    continue;
                }
                if cur_chars < MAX_TOKEN_CHARS {
                    cur.push(l);
                    cur_chars += 1;
                }
            }
        } else {
            flush(&mut cur, &mut cur_chars, &mut out);
        }
    }
    flush(&mut cur, &mut cur_chars, &mut out);
    out
}

/// The exclusive upper bound of the range of strings that start with `prefix`,
/// under the bytewise (UTF-8) order both Rust `str` and DuckDB's default
/// collation / Parquet statistics use: `prefix <= s < prefix_upper(prefix)` iff
/// `s` starts with `prefix`. `None` when there is no such bound (an empty
/// prefix, or one made only of U+10FFFF) — the range is then open-ended.
pub fn prefix_upper(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        let mut next = last as u32 + 1;
        // Skip the surrogate gap; stop at the top of the code space.
        if (0xD800..=0xDFFF).contains(&next) {
            next = 0xE000;
        }
        if let Some(c) = char::from_u32(next) {
            chars.push(c);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_irish_fadas_and_case() {
        assert_eq!(tokenize("Ríomhaire"), vec!["riomhaire"]);
        assert_eq!(tokenize("riomhaire"), tokenize("RÍOMHAIRE"));
        assert_eq!(
            tokenize("Aonach Mór — an t-Aonach"),
            vec!["aonach", "mor", "an", "t", "aonach"]
        );
        // Precomposed and decomposed input are one token.
        assert_eq!(tokenize("caf\u{e9}"), tokenize("cafe\u{301}"));
        assert_eq!(tokenize("café"), vec!["cafe"]);
    }

    #[test]
    fn splits_on_non_alphanumerics_and_keeps_digits() {
        assert_eq!(
            tokenize("Person 123, lemma20000 (see: O'Brien/x_y)"),
            vec!["person", "123", "lemma20000", "see", "o", "brien", "x", "y"]
        );
        assert!(tokenize("").is_empty());
        assert!(tokenize(" \t—…!?").is_empty());
    }

    #[test]
    fn compatibility_forms_fold() {
        // ligature, full-width, superscript
        assert_eq!(tokenize("ﬁle"), vec!["file"]);
        assert_eq!(tokenize("ＡＢＣ１２"), vec!["abc12"]);
        assert_eq!(tokenize("x²"), vec!["x2"]);
        // German sharp s lowercases to itself; Greek final sigma is kept as is.
        assert_eq!(tokenize("Straße"), vec!["straße"]);
        assert_eq!(tokenize("İstanbul"), vec!["istanbul"]);
    }

    #[test]
    fn tamil_keeps_its_vowel_signs_and_stays_one_token() {
        // சென்னை (Chennai): consonants + vowel signs + virama, all combining
        // marks. They are spelling, not diacritics: kept, and not token breaks.
        let t = tokenize("சென்னை வெள்ளம்");
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!(t[0], "சென்னை".nfkd().collect::<String>());
        // Different vowel signs are different words.
        assert_ne!(tokenize("கா"), tokenize("கி"));
        // A zero-width joiner inside a word does not split it.
        assert_eq!(tokenize("க\u{200D}கா").len(), 1);
        // The two-part vowel sign and its decomposed spelling agree.
        assert_eq!(tokenize("கொ"), tokenize("க\u{0BC6}\u{0BBE}"));
    }

    #[test]
    fn long_tokens_are_cut_not_dropped() {
        let long = "á".repeat(200);
        let t = tokenize(&long);
        assert_eq!(t, vec!["a".repeat(MAX_TOKEN_CHARS)]);
        // Query side cuts the same way, so the long word still matches itself.
        assert_eq!(t, tokenize(&"a".repeat(MAX_TOKEN_CHARS + 1)));
    }

    #[test]
    fn tokenize_is_idempotent_on_its_own_output() {
        for s in ["Ríomhaire Mór", "சென்னை", "ﬁle №5 İx", "O'Brien"] {
            for tok in tokenize(s) {
                assert_eq!(tokenize(&tok), vec![tok.clone()], "{s} -> {tok}");
            }
        }
    }

    #[test]
    fn prefix_upper_bounds_exactly_the_prefix_range() {
        assert_eq!(prefix_upper("ab").as_deref(), Some("ac"));
        assert_eq!(prefix_upper("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(prefix_upper(""), None);
        assert_eq!(prefix_upper("\u{10FFFF}"), None);
        // Surrogate gap.
        assert_eq!(prefix_upper("\u{D7FF}").as_deref(), Some("\u{E000}"));
        let up = prefix_upper("rí").unwrap();
        for s in ["rí", "ríomh", "rí\u{10FFFF}z"] {
            assert!("rí" <= s && s < up.as_str());
        }
        assert!("rj" >= up.as_str() || !"rj".starts_with("rí"));
    }

    #[test]
    fn stats_encode_stably() {
        let mut s = TextStats {
            docs: 2,
            ..Default::default()
        };
        s.fields.insert("b".into(), FieldStats { docs: 1, len: 3 });
        s.fields.insert("a".into(), FieldStats { docs: 2, len: 5 });
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(
            json,
            r#"{"docs":2,"fields":{"a":{"docs":2,"len":5},"b":{"docs":1,"len":3}}}"#
        );
        assert_eq!(serde_json::from_str::<TextStats>(&json).unwrap(), s);
    }
}

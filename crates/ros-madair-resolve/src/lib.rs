// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Term resolution**: turn a guessed name into the item it names.
//!
//! A caller that has never seen a head (a language model, typically) has to
//! name its models, fields and vocabulary concepts anyway. This crate is the
//! matching half of resolving such guesses: labelled [`Item`]s with parent
//! links go in, scored [`Candidate`]s and a [`Status`] come out. It reads no
//! files and runs no queries, and builds for `wasm32-unknown-unknown`; loading
//! candidates from a head and running the resolved query live with the reader.
//!
//! ```
//! use ros_madair_resolve::{resolve, Guess, Index, IndexOptions, Item, LabelKind, Params, Status};
//!
//! let items = vec![
//!     Item::new("metals").label(LabelKind::Preferred, "Metals"),
//!     Item::new("colours").label(LabelKind::Preferred, "Colours"),
//!     Item::new("au").label(LabelKind::Preferred, "gold").parent("metals"),
//!     Item::new("yellow-gold").label(LabelKind::Preferred, "gold").parent("colours"),
//! ];
//! let index = Index::build(items, &IndexOptions::default());
//! let params = Params::default();
//!
//! // No hint: the two senses tie exactly, and both come back.
//! let bare = resolve(&index, &Guess::new("gold"), &params, &|_| true, 5);
//! assert_eq!(bare.status, Status::Ambiguous);
//! assert_eq!(bare.candidates.len(), 2);
//!
//! // A hint separates them.
//! let metal = resolve(&index, &Guess::new("gold").under("metals"), &params, &|_| true, 5);
//! assert_eq!(metal.status, Status::Resolved);
//! assert_eq!(index.item(metal.candidates[0].item).id, "au");
//! ```
//!
//! The method and its defaults come from the term-resolution spike
//! (`docs/design/term-resolution-spike.md`); `examples/resolve_eval.rs`
//! re-measures it on the spike's vocabulary and queries.

pub mod bm25;
pub mod index;
pub mod lex;
pub mod matcher;
pub mod onto;
pub mod text;
pub mod vector;

pub use index::{Ancestor, Index, IndexOptions, Item, Label, LabelKind};
pub use matcher::{
    decide_ranked, describe, ranked, resolve, score, score_with, Candidate, Decay, Guess, Outcome,
    Params, Scores, Status, TIE_EPS, TIE_LEAF_SLACK,
};
pub use vector::{
    decide_blended, describe_by_vector, is_description_like, piece_share, query_texts, shortlist,
    sift, sift_notes, subword_artefact, Evidence, Floor, IndexVectors, Offer, QueryVectors,
    Semantic, Shortlist, Withheld, ARTEFACT_SHARE, LEXICAL_FLOOR,
};

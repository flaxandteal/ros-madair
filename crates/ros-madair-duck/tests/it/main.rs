// SPDX-License-Identifier: AGPL-3.0-or-later
//! The integration tests of this crate as ONE test binary: each `tests/*.rs` file is its own
//! executable, and each links all of DuckDB (about 0.9 GB a piece in a debug build). The files
//! here are its modules. Run one with `cargo test --test it <file>::`.
//!
//! A file that sets environment variables stays beside this directory as a binary of its own:
//! the emitter reads them, so it must not share a process with other emitting tests.

#[allow(dead_code, unused_imports)]
#[path = "../support/absence_scan.rs"]
mod absence_scan;
#[allow(dead_code, unused_imports)]
#[path = "../../../ros-madair-emit/tests/support/skos_fixture.rs"]
mod skos_fixture;
#[allow(dead_code, unused_imports)]
#[path = "../support/trust_fixture.rs"]
mod trust_fixture;

mod backlink;
mod bandwidth;
mod behavioral;
mod clustering_spike;
mod correlation;
mod date_intervals;
mod descendant;
mod edge_reverse_index;
mod facets;
mod grid_entry;
mod layer_composition;
mod metadata_cache;
mod model_scope;
mod multifeature;
mod multivalue;
mod nonspatial_render;
mod number_range;
mod offline_slice;
mod ontology_addressing;
mod reference_labels;
mod remote_trust;
mod render_summary;
mod shared_concepts;
mod shared_subplans;
mod slice_trust;
mod term_vectors;
mod text_index;
mod tier;
mod tier_absence;
mod tier_shared_collection;
mod tier_stack;
mod tier_vocabulary;
mod trust_policy;
mod verify;
mod vocabulary_claims;

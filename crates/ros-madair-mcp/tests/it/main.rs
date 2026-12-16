// SPDX-License-Identifier: AGPL-3.0-or-later
//! The integration tests of this crate as ONE test binary: each `tests/*.rs` file is its own
//! executable, and each links all of DuckDB (about 0.9 GB a piece in a debug build). The files
//! here are its modules. Run one with `cargo test --test it <file>::`.
//!
//! A file that sets environment variables stays beside this directory as a binary of its own:
//! the emitter reads them, so it must not share a process with other emitting tests.

#[allow(dead_code, unused_imports)]
#[path = "../support/fixture.rs"]
mod fixture;
#[allow(dead_code, unused_imports)]
#[path = "../support/notes_world.rs"]
mod notes_world;
#[allow(dead_code, unused_imports)]
#[path = "../support/scene_world.rs"]
mod scene_world;
#[allow(dead_code, unused_imports)]
#[path = "../support/structured_world.rs"]
mod structured_world;

mod base_form;
mod bilingual;
mod branch_graft;
mod corrections;
mod extend;
mod fields;
mod graft;
mod memory;
mod realign_asks;
mod reasons;
mod reclassify_kept_id;
mod scene;
mod schema_realignment;
mod semantic;
mod semantic_model;
mod stack;
mod stdio;
mod structured;
mod tools;

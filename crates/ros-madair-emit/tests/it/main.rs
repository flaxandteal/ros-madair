// SPDX-License-Identifier: AGPL-3.0-or-later
//! The integration tests of this crate as ONE test binary: each `tests/*.rs` file is its own
//! executable, and each links all of DuckDB (about 0.9 GB a piece in a debug build). The files
//! here are its modules. Run one with `cargo test --test it <file>::`.
//!
//! A file that sets environment variables stays beside this directory as a binary of its own:
//! the emitter reads them, so it must not share a process with other emitting tests.


mod building_emit;
mod memory_facts;
mod parquet_emit;
mod restate;
mod scale;
mod text_emit;
mod tier_carriers;

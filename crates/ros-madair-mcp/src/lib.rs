// SPDX-License-Identifier: AGPL-3.0-or-later
//! An MCP server over a Rós Madair head, and the resolver behind it.
//!
//! A model that has never seen a head has to name its models, fields and
//! vocabulary terms anyway. This crate lets it guess: a [`request`] is the
//! typed query IR with a guess allowed wherever a model, field or concept
//! appears; [`resolve`] turns it into the IR (models, then fields, then
//! concepts within each field's vocabulary scope) or reports the slots that
//! need a choice; [`tools`] are the four MCP tools over that; [`protocol`] is
//! the stdio loop. The matching itself is `ros-madair-resolve`.
//!
//! See `docs/design/llm-query-resolution.md`.

pub mod config;
pub mod describe;
pub mod explain;
pub mod fields;
pub mod protocol;
pub mod request;
pub mod resolve;
pub mod semantic;
pub mod session;
pub mod slots;
pub mod tools;

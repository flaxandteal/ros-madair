// SPDX-License-Identifier: AGPL-3.0-or-later
//! An MCP server over a Rós Madair head, and the resolver behind it.
//!
//! A model that has never seen a head has to name its models, fields and
//! vocabulary terms anyway. This crate lets it guess: a [`request`] is the
//! typed query IR with a guess allowed wherever a model, field or concept
//! appears; [`resolve`] turns it into the IR (models, then fields, then
//! concepts within each field's vocabulary scope) or reports the slots that
//! need a choice; [`tools`] are the MCP tools over that; [`protocol`] is
//! the stdio loop. The matching itself is `ros-madair-resolve`.
//!
//! Two tools start from a record's NAME instead of a model and a filter, for
//! a caller that uses the head as a memory: [`entity`] (`find`: the records a
//! name may mean, across models, as candidates) and [`scene`] (`scene`: a
//! bounded bundle of fields, links and dated entries about a few records).
//!
//! A server started with a memory directory also has [`memory`] (`remember`):
//! facts written to a per-player contributing layer over the base.
//!
//! Started also with a branch library, it has [`branch`] (`graft`): a
//! published branch added to a model in that layer, checked against the
//! base's ontology (`docs/design/branch-graft.md`).
//!
//! Started with a memory directory and the ontology (a library or none), it
//! has [`extend`] (`extend`): one field or field group added to a model in
//! that layer, for what fits no field and no branch
//! (`docs/design/extend-node.md`). `overview` carries a short structural
//! [`map`] of the models and branches.
//!
//! See `docs/design/llm-query-resolution.md`.

pub mod branch;
pub mod config;
pub mod describe;
pub mod drift;
pub mod entity;
pub mod explain;
pub mod extend;
pub mod fields;
pub mod lang;
pub mod map;
pub mod memory;
pub mod stack;
pub mod protocol;
pub mod request;
pub mod resolve;
pub mod scene;
pub mod semantic;
pub mod session;
pub mod slots;
pub mod tools;

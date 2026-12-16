// SPDX-License-Identifier: AGPL-3.0-or-later
//! `<data_dir>/restate.json`: what an OVERLAY restates of the layers it will
//! be stacked on, because the reader takes it from the topmost layer and the
//! overlay's own input cannot supply it. Optional; a data directory without
//! the file emits exactly as before, and no existing head is affected.
//!
//! ```json
//! {"value_concepts": {"<label value id>": "<concept id>"},
//!  "entries": {"<resource id>": {"geo_descriptor": "…", "render_summary": "…", "render_fields": "…"}}}
//! ```
//!
//! **`value_concepts`.** A `concept` / `concept-list` tile stores the id of a
//! concept's preferred-label VALUE (Arches; alizarin's `coerce_concept_value`),
//! and the concept store is keyed by CONCEPT id: the emitter resolves one to
//! the other through the vocabulary in the data directory. An overlay that
//! writes a concept of a vocabulary the BASE carries has no such files (and
//! must not: a second catalogue would renumber the hierarchy, see the reader's
//! `register_layered_concepts`), so without this map the value id would be
//! indexed as if it were a concept and no filter, facet or roll-up would find
//! the tile. The entries are added to the resolution the data directory's own
//! vocabulary gives; where both name a value id, the data directory's wins.
//! Nothing is written to the head's vocabulary files from here.
//!
//! **`entries`.** In a stack the topmost entry row (`resources_*.parquet`) of a
//! record wins whole, whatever the layers' modes. An overlay that adds one
//! tile to a base record therefore states that record's whole row, and it can
//! compute only what its own tiles show. For the three columns it cannot
//! compute it may restate what the lower layers say:
//!
//! - `geo_descriptor` (the map pin): used when the overlay's own row has none,
//!   that is when the overlay holds no geometry for the record and its
//!   descriptors give no `point`. An overlay that DOES hold a geometry gets
//!   the pin computed from it, as any head does;
//! - `render_summary`, `render_fields` (what a card or list shows without a
//!   hydrate): the restated value is written AS GIVEN, in place of what the
//!   overlay's own tiles would give. The overlay's tiles are a fraction of the
//!   record, so a summary computed from them alone would drop every title and
//!   field the lower layers supply. The price is stated plainly: these two
//!   columns do not reflect the overlay's own values for that record.
//!
//! The same values are written on the record's `grid_*.parquet` rows when the
//! overlay has any (it has them only when it holds a geometry for the record).
//! A record with no entry here is emitted as it always was.
//!
//! **Under a tier the caller vouches for every value here.** The emitter
//! writes a restated value as given; it cannot tell which field a pin or a
//! render column was computed from, so its tier cut does not reach them. An
//! emit that applies a tier must therefore be handed only what a reader under
//! that tier is already shown: the MCP server restates from its own stack when
//! that stack is tiered, and from the RECIPIENT's stack (or nothing) when it
//! cuts a layer for a tier (`docs/design/memory-layer-tier.md`).

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use crate::EmitError;

/// The name of the file in a data directory.
pub const RESTATE_FILE: &str = "restate.json";

/// One record's restated entry-row columns (each a JSON string, as stored).
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestatedEntry {
    #[serde(default)]
    pub geo_descriptor: Option<String>,
    #[serde(default)]
    pub render_summary: Option<String>,
    #[serde(default)]
    pub render_fields: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Restate {
    #[serde(default)]
    pub value_concepts: HashMap<String, String>,
    #[serde(default)]
    pub entries: HashMap<String, RestatedEntry>,
}

/// Read `<data_dir>/restate.json`. Absent: nothing restated. Present and not
/// of the documented shape: the emit fails, naming the file (a mistyped key
/// would otherwise silently restate nothing).
pub(crate) fn load(data_dir: &Path) -> Result<Restate, EmitError> {
    let path = data_dir.join(RESTATE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Restate::default()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display()).into()),
    };
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("rm-restate-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn absent_is_empty_and_a_wrong_shape_fails() {
        let d = scratch("absent");
        let r = load(&d).unwrap();
        assert!(r.value_concepts.is_empty() && r.entries.is_empty());
        std::fs::write(
            d.join(RESTATE_FILE),
            r#"{"value_concepts": {"v": "c"}, "entries": {"r": {"geo_descriptor": "p"}}}"#,
        )
        .unwrap();
        let r = load(&d).unwrap();
        assert_eq!(r.value_concepts["v"], "c");
        assert_eq!(r.entries["r"].geo_descriptor.as_deref(), Some("p"));
        assert!(r.entries["r"].render_fields.is_none());
        std::fs::write(d.join(RESTATE_FILE), r#"{"entry": {}}"#).unwrap();
        let e = load(&d).unwrap_err().to_string();
        assert!(e.contains("restate.json") && e.contains("entry"), "{e}");
    }
}

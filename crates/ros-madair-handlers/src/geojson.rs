// SPDX-License-Identifier: AGPL-3.0-or-later
//! Checking a GeoJSON value before it is stored as the value of a
//! `geojson-feature-collection` field, and summarising one for an answer.
//!
//! This is the ONE place a geometry written into a head is validated. It is
//! here, in the crate every other crate depends on and that builds for the
//! browser, so that any writer can call it: the MCP `remember` tool does, and
//! an application whose user draws a shape on a map should call the same
//! function before it emits an overlay. `serde_json` only: no geometry
//! library.
//!
//! [`feature_collection`] takes a Geometry, a Feature or a FeatureCollection
//! and returns the FeatureCollection a tile stores (the form the emitter's
//! bounding box and the reader's exact `ST_Intersects` step both read:
//! `features[i].geometry`). It refuses, saying why, anything that is not
//! well-formed GeoJSON (RFC 7946) in these respects:
//!
//! - an unknown or missing `type`; a FeatureCollection with no features; a
//!   Feature with no geometry (a `null` geometry locates nothing);
//! - a position that is not `[lng, lat]` or `[lng, lat, alt]` of finite
//!   numbers, or whose longitude is outside -180..180 or latitude outside
//!   -90..90 (the grid and every bounding box are in degrees);
//! - a LineString with fewer than two positions;
//! - a polygon ring with fewer than four positions or whose last position is
//!   not its first (an unclosed ring);
//! - a GeometryCollection nested more than [`MAX_DEPTH`] deep, or empty;
//! - more than [`MAX_POSITIONS`] positions or [`MAX_FEATURES`] features, or a
//!   serialised size over [`MAX_BYTES`].
//!
//! It does NOT check ring winding order, self-intersection, or that a hole
//! lies inside its shell: a reader's spatial extension decides what such a
//! shape intersects, and the coarse bounding box is right for it regardless.

use serde_json::{json, Map, Value};

/// Positions (coordinate pairs) one stored value may hold.
pub const MAX_POSITIONS: usize = 20_000;
/// Features one stored value may hold.
pub const MAX_FEATURES: usize = 500;
/// The serialised size, in bytes, one stored value may have.
pub const MAX_BYTES: usize = 1_000_000;
/// How deep GeometryCollections may nest.
pub const MAX_DEPTH: usize = 4;

/// What a checked value covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Extent {
    pub features: usize,
    pub positions: usize,
    /// `[min_lng, min_lat, max_lng, max_lat]`.
    pub bbox: [f64; 4],
    /// The geometry types present, in first-seen order.
    pub types: Vec<String>,
}

struct Walk {
    positions: usize,
    bbox: Option<[f64; 4]>,
    types: Vec<String>,
}

impl Walk {
    fn position(&mut self, v: &Value, at: &str) -> Result<[f64; 2], String> {
        let a = v.as_array().ok_or_else(|| {
            format!(
                "{at}: a position must be [longitude, latitude], got {}",
                brief(v)
            )
        })?;
        if a.len() < 2 || a.len() > 3 {
            return Err(format!("{at}: a position must be [longitude, latitude] (optionally an altitude), got {} numbers", a.len()));
        }
        let mut n = [0.0f64; 2];
        for (i, x) in a.iter().enumerate() {
            let f = x
                .as_f64()
                .filter(|f| f.is_finite())
                .ok_or_else(|| format!("{at}: coordinate {} is not a finite number", brief(x)))?;
            if i < 2 {
                n[i] = f;
            }
        }
        if !(-180.0..=180.0).contains(&n[0]) || !(-90.0..=90.0).contains(&n[1]) {
            return Err(format!(
                "{at}: [{}, {}] is not a longitude in -180..180 and a latitude in -90..90 (GeoJSON positions are [longitude, latitude], in degrees)",
                n[0], n[1]
            ));
        }
        self.positions += 1;
        if self.positions > MAX_POSITIONS {
            return Err(format!("the geometry has more than {MAX_POSITIONS} positions, the most one stored value may hold"));
        }
        self.bbox = Some(match self.bbox {
            None => [n[0], n[1], n[0], n[1]],
            Some(b) => [
                b[0].min(n[0]),
                b[1].min(n[1]),
                b[2].max(n[0]),
                b[3].max(n[1]),
            ],
        });
        Ok(n)
    }

    fn line(&mut self, v: &Value, at: &str, ring: bool) -> Result<(), String> {
        let a = v
            .as_array()
            .ok_or_else(|| format!("{at}: expected a list of positions, got {}", brief(v)))?;
        let need = if ring { 4 } else { 2 };
        if a.len() < need {
            return Err(format!(
                "{at}: {} needs at least {need} positions, got {}",
                if ring { "a polygon ring" } else { "a line" },
                a.len()
            ));
        }
        let mut first = None;
        let mut last = [0.0; 2];
        for (i, p) in a.iter().enumerate() {
            last = self.position(p, &format!("{at}[{i}]"))?;
            first.get_or_insert(last);
        }
        if ring && first != Some(last) {
            return Err(format!(
                "{at}: the ring is not closed (its last position must repeat its first)"
            ));
        }
        Ok(())
    }

    fn list<'v>(v: &'v Value, at: &str, what: &str) -> Result<&'v Vec<Value>, String> {
        let a = v
            .as_array()
            .ok_or_else(|| format!("{at}: expected a list of {what}, got {}", brief(v)))?;
        if a.is_empty() {
            return Err(format!("{at}: an empty list of {what}"));
        }
        Ok(a)
    }

    fn geometry(&mut self, v: &Value, at: &str, depth: usize) -> Result<(), String> {
        let o = v
            .as_object()
            .ok_or_else(|| format!("{at}: a geometry must be an object, got {}", brief(v)))?;
        let kind = o
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{at}: a geometry needs a \"type\""))?;
        if kind == "GeometryCollection" {
            if depth >= MAX_DEPTH {
                return Err(format!(
                    "{at}: GeometryCollections nested more than {MAX_DEPTH} deep"
                ));
            }
            let parts = o
                .get("geometries")
                .ok_or_else(|| format!("{at}: a GeometryCollection needs \"geometries\""))?;
            for (i, g) in Self::list(parts, at, "geometries")?.iter().enumerate() {
                self.geometry(g, &format!("{at}.geometries[{i}]"), depth + 1)?;
            }
            return Ok(());
        }
        let c = o
            .get("coordinates")
            .ok_or_else(|| format!("{at}: a {kind} needs \"coordinates\""))?;
        let at_c = format!("{at}.coordinates");
        match kind {
            "Point" => {
                self.position(c, &at_c)?;
            }
            "MultiPoint" => {
                for (i, p) in Self::list(c, &at_c, "positions")?.iter().enumerate() {
                    self.position(p, &format!("{at_c}[{i}]"))?;
                }
            }
            "LineString" => self.line(c, &at_c, false)?,
            "MultiLineString" => {
                for (i, l) in Self::list(c, &at_c, "lines")?.iter().enumerate() {
                    self.line(l, &format!("{at_c}[{i}]"), false)?;
                }
            }
            "Polygon" => {
                for (i, r) in Self::list(c, &at_c, "rings")?.iter().enumerate() {
                    self.line(r, &format!("{at_c}[{i}]"), true)?;
                }
            }
            "MultiPolygon" => {
                for (i, p) in Self::list(c, &at_c, "polygons")?.iter().enumerate() {
                    for (j, r) in Self::list(p, &format!("{at_c}[{i}]"), "rings")?.iter().enumerate() {
                        self.line(r, &format!("{at_c}[{i}][{j}]"), true)?;
                    }
                }
            }
            other => {
                return Err(format!(
                    "{at}: \"{other}\" is not a GeoJSON geometry type (Point, MultiPoint, LineString, MultiLineString, Polygon, MultiPolygon, GeometryCollection)"
                ))
            }
        }
        if !self.types.iter().any(|t| t == kind) {
            self.types.push(kind.to_string());
        }
        Ok(())
    }
}

fn brief(v: &Value) -> String {
    let text = v.to_string();
    if text.chars().count() > 60 {
        format!("{}…", text.chars().take(60).collect::<String>())
    } else {
        text
    }
}

fn feature(walk: &mut Walk, v: &Value, at: &str) -> Result<Value, String> {
    let o = v
        .as_object()
        .ok_or_else(|| format!("{at}: a feature must be an object, got {}", brief(v)))?;
    if o.get("type").and_then(Value::as_str) != Some("Feature") {
        return Err(format!(
            "{at}: expected a Feature, got type {}",
            o.get("type").map(brief).unwrap_or_else(|| "(none)".into())
        ));
    }
    let g = o
        .get("geometry")
        .filter(|g| !g.is_null())
        .ok_or_else(|| format!("{at}: the feature has no geometry, so it locates nothing"))?;
    walk.geometry(g, &format!("{at}.geometry"), 0)?;
    let properties = match o.get("properties") {
        None | Some(Value::Null) => json!({}),
        Some(p @ Value::Object(_)) => p.clone(),
        Some(p) => {
            return Err(format!(
                "{at}.properties: must be an object, got {}",
                brief(p)
            ))
        }
    };
    let mut out = Map::new();
    out.insert("type".into(), json!("Feature"));
    if let Some(id) = o.get("id").filter(|i| i.is_string() || i.is_number()) {
        out.insert("id".into(), id.clone());
    }
    out.insert("properties".into(), properties);
    out.insert("geometry".into(), g.clone());
    Ok(Value::Object(out))
}

/// Check `value` (a GeoJSON Geometry, Feature or FeatureCollection) and give
/// back the FeatureCollection to store, with what it covers. `Err` is the
/// reason it cannot be stored, naming where in the value the fault is. See
/// the module documentation for what is and is not checked.
pub fn feature_collection(value: &Value) -> Result<(Value, Extent), String> {
    let o = value
        .as_object()
        .ok_or_else(|| format!("a geometry must be a GeoJSON object (a Geometry, a Feature or a FeatureCollection), got {}", brief(value)))?;
    let kind = o
        .get("type")
        .and_then(Value::as_str)
        .ok_or("the GeoJSON object has no \"type\"")?;
    let mut walk = Walk {
        positions: 0,
        bbox: None,
        types: Vec::new(),
    };
    let features: Vec<Value> = match kind {
        "FeatureCollection" => {
            let list = o
                .get("features")
                .and_then(Value::as_array)
                .ok_or("a FeatureCollection needs a \"features\" list")?;
            if list.is_empty() {
                return Err("the FeatureCollection has no features, so it locates nothing".into());
            }
            if list.len() > MAX_FEATURES {
                return Err(format!("the FeatureCollection has {} features; at most {MAX_FEATURES} may be stored in one value", list.len()));
            }
            let mut out = Vec::with_capacity(list.len());
            for (i, f) in list.iter().enumerate() {
                out.push(feature(&mut walk, f, &format!("features[{i}]"))?);
            }
            out
        }
        "Feature" => vec![feature(&mut walk, value, "feature")?],
        _ => {
            walk.geometry(value, "geometry", 0)?;
            vec![json!({"type": "Feature", "properties": {}, "geometry": value})]
        }
    };
    let bbox = walk.bbox.ok_or("the geometry has no positions")?;
    let stored = json!({"type": "FeatureCollection", "features": features});
    let bytes = stored.to_string().len();
    if bytes > MAX_BYTES {
        return Err(format!("the geometry is {bytes} bytes as stored; at most {MAX_BYTES} may be stored in one value"));
    }
    let extent = Extent {
        features: stored["features"].as_array().map_or(0, Vec::len),
        positions: walk.positions,
        bbox,
        types: walk.types,
    };
    Ok((stored, extent))
}

/// A stored geometry in a few words, for an answer that should not carry
/// every coordinate: `{"geometry": "Polygon", "features": 1, "positions": 5,
/// "bbox": [min_lng, min_lat, max_lng, max_lat]}`. `None` when `value` is
/// not a geometry this module would store (it is then shown as it is).
pub fn summary(value: &Value) -> Option<Value> {
    let (_, extent) = feature_collection(value).ok()?;
    Some(summary_of(&extent))
}

/// [`summary`] of an [`Extent`] already in hand.
pub fn summary_of(extent: &Extent) -> Value {
    json!({
        "geometry": extent.types.join(", "),
        "features": extent.features,
        "positions": extent.positions,
        "bbox": extent.bbox,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(v: Value) -> String {
        feature_collection(&v).expect_err("should be refused")
    }

    #[test]
    fn a_geometry_a_feature_and_a_collection_all_become_a_collection() {
        let point = json!({"type": "Point", "coordinates": [-6.2, 53.3]});
        let (fc, extent) = feature_collection(&point).unwrap();
        assert_eq!(
            fc,
            json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry": point}]})
        );
        assert_eq!(
            extent,
            Extent {
                features: 1,
                positions: 1,
                bbox: [-6.2, 53.3, -6.2, 53.3],
                types: vec!["Point".into()]
            }
        );
        let feature = json!({"type": "Feature", "id": 7, "properties": {"name": "ford"}, "geometry": point, "junk": 1});
        let (fc, _) = feature_collection(&feature).unwrap();
        assert_eq!(
            fc["features"][0],
            json!({"type": "Feature", "id": 7, "properties": {"name": "ford"}, "geometry": point})
        );
        // Idempotent: what is stored is accepted again, unchanged.
        assert_eq!(feature_collection(&fc).unwrap().0, fc);
        let poly = json!({"type": "Polygon", "coordinates": [[[0, 0], [2, 0], [2, 1], [0, 0]]]});
        let both = json!({"type": "FeatureCollection", "features": [
            {"type": "Feature", "properties": null, "geometry": poly}, feature]});
        let (fc, extent) = feature_collection(&both).unwrap();
        assert_eq!(fc["features"][0]["properties"], json!({}));
        assert_eq!(extent.bbox, [-6.2, 0.0, 2.0, 53.3]);
        assert_eq!(extent.types, ["Polygon", "Point"]);
        assert_eq!(
            summary(&both).unwrap(),
            json!({"geometry": "Polygon, Point", "features": 2, "positions": 5, "bbox": [-6.2, 0.0, 2.0, 53.3]})
        );
    }

    #[test]
    fn what_is_not_well_formed_is_refused_with_where() {
        assert!(refused(json!("POINT(1 2)")).contains("must be a GeoJSON object"));
        assert!(refused(json!({"coordinates": [1, 2]})).contains("no \"type\""));
        assert!(refused(json!({"type": "Circle", "coordinates": [1, 2]}))
            .contains("not a GeoJSON geometry type"));
        assert!(refused(json!({"type": "Point"})).contains("needs \"coordinates\""));
        assert!(refused(json!({"type": "Point", "coordinates": [1]})).contains("got 1 numbers"));
        assert!(refused(json!({"type": "Point", "coordinates": ["1", 2]}))
            .contains("not a finite number"));
        assert!(
            refused(json!({"type": "Point", "coordinates": [53.3, -186.2]}))
                .contains("latitude in -90..90")
        );
        assert!(refused(json!({"type": "Point", "coordinates": [200, 5]}))
            .contains("longitude in -180..180"));
        assert!(
            refused(json!({"type": "LineString", "coordinates": [[0, 0]]}))
                .contains("at least 2 positions")
        );
        let open =
            refused(json!({"type": "Polygon", "coordinates": [[[0, 0], [2, 0], [2, 1], [0, 1]]]}));
        assert!(
            open.contains("geometry.coordinates[0]") && open.contains("not closed"),
            "{open}"
        );
        assert!(
            refused(json!({"type": "Polygon", "coordinates": [[[0, 0], [2, 0], [0, 0]]]}))
                .contains("at least 4 positions")
        );
        assert!(
            refused(json!({"type": "Polygon", "coordinates": []})).contains("empty list of rings")
        );
        assert!(
            refused(json!({"type": "FeatureCollection", "features": []})).contains("no features")
        );
        assert!(
            refused(json!({"type": "Feature", "properties": {}, "geometry": null}))
                .contains("no geometry")
        );
        assert!(refused(json!({"type": "FeatureCollection", "features": [{"type": "Point", "coordinates": [0, 0]}]})).contains("expected a Feature"));
        assert!(
            refused(json!({"type": "GeometryCollection", "geometries": []}))
                .contains("empty list of geometries")
        );
        let mut nested = json!({"type": "Point", "coordinates": [0, 0]});
        for _ in 0..=MAX_DEPTH {
            nested = json!({"type": "GeometryCollection", "geometries": [nested]});
        }
        assert!(refused(nested).contains("nested more than"));
        // NaN and infinity cannot be written in JSON; a null where a number
        // belongs is what a serialiser makes of them.
        assert!(refused(json!({"type": "Point", "coordinates": [null, 2]}))
            .contains("not a finite number"));
    }

    #[test]
    fn the_size_limits_are_enforced() {
        let line: Vec<Value> = (0..=MAX_POSITIONS)
            .map(|i| json!([(i % 360) as f64 - 180.0, 0]))
            .collect();
        assert!(refused(json!({"type": "LineString", "coordinates": line})).contains("more than"));
        let many: Vec<Value> =
            (0..=MAX_FEATURES).map(|_| json!({"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [0, 0]}})).collect();
        assert!(
            refused(json!({"type": "FeatureCollection", "features": many})).contains("at most")
        );
        let fat = json!({"type": "Feature", "properties": {"blob": "x".repeat(MAX_BYTES)}, "geometry": {"type": "Point", "coordinates": [0, 0]}});
        assert!(refused(fat).contains("bytes as stored"));
    }
}

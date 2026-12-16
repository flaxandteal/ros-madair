// SPDX-License-Identifier: AGPL-3.0-or-later
//! `terms_vectors.parquet` through the reader: lookup by string, the layer
//! rule (union by string; a layer in another vector space is ignored with a
//! stated reason; vectors of two models are never mixed), and the verify gate.
//!
//! The supplier is the format crate's model-free `HashingEmbedder`: the file
//! and its composition are under test, not an embedding.

use std::fs;
use std::path::{Path, PathBuf};

use ros_madair_duck::{DuckReader, LayerVectorStatus, TrustPolicy};
use ros_madair_emit::vectors::{write_term_vectors, TermStrings};
use ros_madair_format::term_vectors::{quantize, Embedder, HashingEmbedder, SCALE};
use ros_madair_format::TERM_VECTORS_FILE;

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("rm-duck-termvec-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One tiny tiles parquet (the columns `open_layers` needs).
fn write_tiles(dir: &Path, resource: &str) {
    let con = duckdb::Connection::open_in_memory().unwrap();
    con.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES \
            ('{resource}','ng1','t-{resource}',NULL,0,'{{}}','Alpha',NULL,NULL,NULL,NULL,NULL,NULL)\
         ) t(resource_id, nodegroup_id, tileid, parenttile_id, sortorder, data, \
            descriptor_name, concept_ids, q_ordered, geo_min_lng, geo_max_lng, \
            geo_min_lat, geo_max_lat)) TO '{}' (FORMAT PARQUET)",
        dir.join("tiles_test.parquet").display()
    ))
    .unwrap();
}

fn strings(labels: &[&str], notes: &[&str]) -> TermStrings {
    TermStrings {
        labels: labels.iter().map(|s| s.to_string()).collect(),
        notes: notes.iter().map(|s| s.to_string()).collect(),
    }
}

fn layer(
    tag: &str,
    tiles: bool,
    embedder: &HashingEmbedder,
    labels: &[&str],
    notes: &[&str],
) -> PathBuf {
    let dir = scratch(tag);
    if tiles {
        write_tiles(&dir, tag);
    }
    write_term_vectors(
        &dir.join(TERM_VECTORS_FILE),
        &strings(labels, notes),
        embedder,
    )
    .unwrap();
    dir
}

fn q(e: &HashingEmbedder, text: &str) -> Vec<i8> {
    quantize(&e.embed(&[text]).unwrap()[0], SCALE)
}

#[test]
fn a_string_is_looked_up_by_its_exact_text_in_its_own_channel() {
    let e = HashingEmbedder::new("toy-a", 16);
    let head = layer(
        "one",
        true,
        &e,
        &["gold", "aurum", "Materials"],
        &["A soft yellow metal.", "gold"],
    );
    let r = DuckReader::open_layers(&[&head]).unwrap();
    assert!(r.has_term_vectors());
    let load = r.term_vectors(None).unwrap();
    assert_eq!(load.layers.len(), 1);
    assert_eq!(
        load.layers[0].status,
        LayerVectorStatus::Used {
            labels: 3,
            notes: 2
        }
    );
    let v = load.vectors.expect("vectors");
    assert_eq!(v.space, *e.space());
    assert_eq!((v.labels(), v.notes()), (3, 2));
    assert_eq!(v.label("gold").unwrap(), q(&e, "gold").as_slice());
    assert_eq!(
        v.note("A soft yellow metal.").unwrap(),
        q(&e, "A soft yellow metal.").as_slice()
    );
    // Exact text: no folding.
    assert!(v.label("Gold").is_none());
    // The channels are separate tables: a note is not a label.
    assert!(v.label("A soft yellow metal.").is_none());
    assert!(v.note("aurum").is_none());
    assert!(v.note("gold").is_some());
}

#[test]
fn a_reader_with_no_vector_file_says_so() {
    let dir = scratch("none");
    write_tiles(&dir, "none");
    let r = DuckReader::open_layers(&[&dir]).unwrap();
    assert!(!r.has_term_vectors());
    let load = r.term_vectors(None).unwrap();
    assert!(load.vectors.is_none());
    assert_eq!(load.layers[0].status, LayerVectorStatus::Absent);
}

#[test]
fn layers_of_one_space_are_the_union_of_their_strings() {
    let e = HashingEmbedder::new("toy-a", 16);
    let base = layer(
        "base",
        true,
        &e,
        &["gold", "stone"],
        &["A soft yellow metal."],
    );
    // A synonym overlay: only a vector file, for the strings it adds.
    let overlay = layer("syn", false, &e, &["aurum", "gold"], &[]);
    let middle = scratch("plain");
    write_tiles(&middle, "plain");
    let r = DuckReader::open_layers(&[&base, &middle, &overlay]).unwrap();
    let load = r.term_vectors(None).unwrap();
    assert_eq!(
        load.layers
            .iter()
            .map(|l| l.status.clone())
            .collect::<Vec<_>>(),
        vec![
            LayerVectorStatus::Used {
                labels: 2,
                notes: 1
            },
            LayerVectorStatus::Absent,
            LayerVectorStatus::Used {
                labels: 2,
                notes: 0
            },
        ]
    );
    let v = load.vectors.unwrap();
    assert_eq!((v.labels(), v.notes()), (3, 1));
    for s in ["gold", "stone", "aurum"] {
        assert_eq!(v.label(s).unwrap(), q(&e, s).as_slice(), "{s}");
    }
}

#[test]
fn a_layer_embedded_with_another_model_is_ignored_with_the_reason() {
    let a = HashingEmbedder::new("toy-a", 16);
    let b = HashingEmbedder::new("toy-b", 16);
    let wide = HashingEmbedder::new("toy-a", 32);
    let base = layer("base-a", true, &a, &["gold", "stone"], &[]);
    let other = layer("over-b", false, &b, &["aurum", "gold"], &[]);
    let longer = layer("over-wide", false, &wide, &["obsidian"], &[]);
    let r = DuckReader::open_layers(&[&base, &other, &longer]).unwrap();

    // Nothing asked for: the lowest layer's space is the one in use.
    let load = r.term_vectors(None).unwrap();
    let v = load.vectors.unwrap();
    assert_eq!(v.space.model, "toy-a");
    assert_eq!(v.labels(), 2);
    // "gold" is the base's vector, not the other model's.
    assert_eq!(v.label("gold").unwrap(), q(&a, "gold").as_slice());
    assert_ne!(v.label("gold").unwrap(), q(&b, "gold").as_slice());
    assert!(
        v.label("aurum").is_none(),
        "a string only the ignored layer embedded has no vector"
    );
    assert!(v.label("obsidian").is_none());
    match &load.layers[1].status {
        LayerVectorStatus::Ignored { reason } => {
            assert_eq!(reason, "embedded with model 'toy-b', not 'toy-a'")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(load.layers[1].space.as_ref().unwrap().model, "toy-b");
    match &load.layers[2].status {
        LayerVectorStatus::Ignored { reason } => assert_eq!(reason, "vectors of length 32, not 16"),
        other => panic!("{other:?}"),
    }

    // The caller's model decides when it says which it holds: now the BASE is
    // the one in another space.
    let load = r.term_vectors(Some(b.space())).unwrap();
    let v = load.vectors.unwrap();
    assert_eq!(v.space.model, "toy-b");
    assert_eq!(v.label("gold").unwrap(), q(&b, "gold").as_slice());
    assert!(v.label("stone").is_none());
    assert!(
        matches!(&load.layers[0].status, LayerVectorStatus::Ignored { reason } if reason.contains("model 'toy-a', not 'toy-b'"))
    );
    assert_eq!(
        load.layers[1].status,
        LayerVectorStatus::Used {
            labels: 2,
            notes: 0
        }
    );

    // A model no layer was embedded with: every file ignored, no vectors.
    let none = HashingEmbedder::new("toy-c", 16);
    let load = r.term_vectors(Some(none.space())).unwrap();
    assert!(load.vectors.is_none());
    assert!(load
        .layers
        .iter()
        .all(|l| matches!(l.status, LayerVectorStatus::Ignored { .. })));
}

#[test]
fn a_file_without_the_footer_is_ignored_not_guessed_at() {
    let e = HashingEmbedder::new("toy-a", 4);
    let base = layer("base-ok", true, &e, &["gold"], &[]);
    let bare = scratch("bare");
    let con = duckdb::Connection::open_in_memory().unwrap();
    con.execute_batch(&format!(
        "COPY (SELECT 'label' AS channel, 'abc' AS key, [1,2,3,4]::TINYINT[] AS vec) TO '{}' (FORMAT PARQUET)",
        bare.join(TERM_VECTORS_FILE).display()
    ))
    .unwrap();
    let r = DuckReader::open_layers(&[&base, &bare]).unwrap();
    let load = r.term_vectors(None).unwrap();
    assert_eq!(load.vectors.unwrap().labels(), 1);
    assert!(
        matches!(&load.layers[1].status, LayerVectorStatus::Ignored { reason } if reason.contains("no term-vector metadata")),
        "{:?}",
        load.layers[1].status
    );
}

#[test]
fn the_verify_gate_covers_the_vector_file() {
    let e = HashingEmbedder::new("toy-a", 16);
    let head = layer(
        "signed",
        true,
        &e,
        &["gold", "stone"],
        &["A soft yellow metal."],
    );
    let key = scratch("key").join("signing.key");
    ros_madair_emit::seal_and_sign(&head, &key, None).expect("sign");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert!(
        manifest["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["path"] == TERM_VECTORS_FILE),
        "the sealed manifest lists the vector file"
    );
    let strict = TrustPolicy::strict_any_signer();
    let r = DuckReader::open_layers_with_policy(&[&head], &strict).expect("a signed head opens");
    assert_eq!(r.term_vectors(None).unwrap().vectors.unwrap().labels(), 2);
    drop(r);

    // Replace the vectors after signing (a different model's, say): refused.
    let other = HashingEmbedder::new("toy-b", 16);
    write_term_vectors(
        &head.join(TERM_VECTORS_FILE),
        &strings(&["gold", "stone"], &[]),
        &other,
    )
    .unwrap();
    let err = match DuckReader::open_layers(&[&head]) {
        Ok(_) => panic!("an altered vector file must refuse the open"),
        Err(e) => e.to_string(),
    };
    assert!(
        err.contains(TERM_VECTORS_FILE)
            || err.to_lowercase().contains("altered")
            || err.contains("hash"),
        "{err}"
    );

    // And one dropped into a sealed head that never listed it: refused too.
    let plain = scratch("sealed-plain");
    write_tiles(&plain, "sealed");
    ros_madair_emit::seal_and_sign(&plain, &key, None).expect("sign");
    write_term_vectors(&plain.join(TERM_VECTORS_FILE), &strings(&["gold"], &[]), &e).unwrap();
    assert!(
        DuckReader::open_layers(&[&plain]).is_err(),
        "an unlisted vector file must refuse the open"
    );
}

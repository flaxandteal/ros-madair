// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The Parquet metadata cache and staleness** — why
//! `DEFAULT_PARQUET_METADATA_CACHE` is what it is.
//!
//! With `parquet_metadata_cache` on, DuckDB keeps each Parquet file's footer
//! (schema, row-group offsets, min/max statistics) in a per-database cache keyed
//! by path, and re-uses it when the file's *version tag* is unchanged. For a local
//! file (DuckDB 1.5.6, `GetPosixVersionTag` in `src/common/local_file_system.cpp`)
//! the tag is `(st_dev, st_ino, st_size, st_mtime in whole seconds)`. The file's
//! bytes are never consulted.
//!
//! An app re-emits a head in place while a reader exists (the notes overlay does
//! so on every write). These tests rewrite a head under a live reader and check
//! what the reader then returns — in the ordinary cases, and in the one the tag
//! cannot see: same inode, same size, same mtime second.

use std::path::{Path, PathBuf};

use ros_madair_duck::DuckReader;

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-mdcache-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Write a one-model head at `dir`: `tiles_test.parquet` holding one tile for each
/// of `ids`, each carrying `payload`. Ids of equal length and payloads of equal
/// length give files of equal size.
fn write_head(dir: &Path, ids: &[&str], payload: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let rows = ids
        .iter()
        .map(|id| {
            format!(
                "('{id}','ng1','t-{id}',NULL,0,'{{\"v\":\"{payload}\"}}','{id}',NULL,NULL,NULL,NULL,NULL,NULL)"
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let con = duckdb::Connection::open_in_memory().unwrap();
    con.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES {rows}) t(resource_id, nodegroup_id, tileid, parenttile_id, \
            sortorder, data, descriptor_name, concept_ids, q_ordered, geo_min_lng, geo_max_lng, \
            geo_min_lat, geo_max_lat) ORDER BY resource_id) \
         TO '{}' (FORMAT PARQUET)",
        dir.join("tiles_test.parquet").display()
    ))
    .unwrap();
}

fn glob(dir: &Path) -> String {
    dir.join("tiles_*.parquet").to_str().unwrap().to_string()
}
fn open(dir: &Path, cache: bool) -> DuckReader {
    let duck = DuckReader::open(&glob(dir)).expect("open");
    duck.set_parquet_metadata_cache(cache).unwrap();
    assert_eq!(duck.parquet_metadata_cache().unwrap(), cache);
    duck
}
fn open_layered(dir: &Path, cache: bool) -> DuckReader {
    let duck = DuckReader::open_layers(&[dir]).expect("open_layers");
    duck.set_parquet_metadata_cache(cache).unwrap();
    duck
}
/// What the reader says is in the head: every resource id, and whether a
/// PREDICATE read (pruned on the footer's min/max statistics) finds each of `probe`.
fn view(duck: &DuckReader, probe: &[&str]) -> (Vec<String>, Vec<bool>) {
    let mut ids = duck.tile_resource_ids().unwrap();
    ids.sort();
    let found = probe
        .iter()
        .map(|id| !duck.resource_data_blobs(id).unwrap().is_empty())
        .collect();
    (ids, found)
}
fn strs(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

/// The reader API: on by default for local openers, switchable either way per reader.
#[test]
#[allow(clippy::assertions_on_constants)]
fn the_cache_is_on_by_default_locally_and_can_be_switched() {
    let dir = scratch("api");
    write_head(&dir, &["r1"], "a");
    assert!(ros_madair_duck::DEFAULT_PARQUET_METADATA_CACHE);
    for duck in [
        DuckReader::open(&glob(&dir)).unwrap(),
        DuckReader::open_layers(&[dir.as_path()]).unwrap(),
    ] {
        assert!(duck.parquet_metadata_cache().unwrap());
        assert_eq!(view(&duck, &["r1"]), (strs(&["r1"]), vec![true]));
        duck.set_parquet_metadata_cache(false).unwrap();
        assert!(!duck.parquet_metadata_cache().unwrap());
        assert_eq!(view(&duck, &["r1"]), (strs(&["r1"]), vec![true]));
        duck.set_parquet_metadata_cache(true).unwrap();
        assert!(duck.parquet_metadata_cache().unwrap());
    }
}

/// The ordinary re-emit: remove the directory, write a head with different data
/// under the same file names. With the cache ON, a reader that was already open
/// and a reader opened afterwards both see the new data — the rewritten file is a
/// new inode (and here a different size), so its version tag differs.
#[test]
fn a_re_emitted_head_is_seen_with_the_cache_on() {
    for layered in [false, true] {
        let dir = scratch("reemit");
        write_head(&dir, &["r1", "r2"], "old");
        let live = if layered {
            open_layered(&dir, true)
        } else {
            open(&dir, true)
        };
        // Warm the cache.
        assert_eq!(
            view(&live, &["r1", "r5"]),
            (strs(&["r1", "r2"]), vec![true, false])
        );

        std::fs::remove_dir_all(&dir).unwrap();
        write_head(&dir, &["r5", "r6", "r7"], "new-and-longer");

        let want = (strs(&["r5", "r6", "r7"]), vec![false, true]);
        assert_eq!(view(&live, &["r1", "r5"]), want, "the reader that was open");
        let fresh = if layered {
            open_layered(&dir, true)
        } else {
            open(&dir, true)
        };
        assert_eq!(
            view(&fresh, &["r1", "r5"]),
            want,
            "a reader opened afterwards"
        );
    }
}

/// A re-emit that happens to produce a file of the SAME size, immediately (so
/// normally within the same second). Still seen here, because remove-and-recreate
/// gave the file a new inode. NOTE this rests on the filesystem not handing the
/// freed inode number straight back (ext4 can; then this case is the next test).
#[test]
fn a_same_size_re_emit_is_seen_when_the_inode_changes() {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("samesize");
    let file = dir.join("tiles_test.parquet");
    write_head(&dir, &["r1", "r2"], "a");
    let before = std::fs::metadata(&file).unwrap();
    let live = open(&dir, true);
    assert_eq!(
        view(&live, &["r1", "r5"]),
        (strs(&["r1", "r2"]), vec![true, false])
    );

    std::fs::remove_dir_all(&dir).unwrap();
    write_head(&dir, &["r5", "r6"], "b");
    let after = std::fs::metadata(&file).unwrap();
    assert_eq!(before.len(), after.len(), "the rewrite is the same size");
    if before.ino() == after.ino() && before.mtime() == after.mtime() {
        eprintln!("inode AND mtime second reused: this run is the unsafe case, skipping");
        return;
    }

    let want = (strs(&["r5", "r6"]), vec![false, true]);
    assert_eq!(view(&live, &["r1", "r5"]), want, "the reader that was open");
    assert_eq!(
        view(&open(&dir, true), &["r1", "r5"]),
        want,
        "a fresh reader"
    );
}

/// **The case the version tag cannot see** — and the reason the cache is not on
/// by default.
///
/// The file is rewritten with different content but the same inode, size and
/// mtime second (an in-place overwrite; equally, a remove-and-re-emit on a
/// filesystem that hands the inode number straight back, within one second, to
/// the same size). DuckDB's version tag is unchanged, so a reader that was
/// already open keeps the OLD footer — including its min/max statistics — and
/// prunes with it: a lookup of a resource that IS in the new file returns nothing.
///
/// What this test pins down:
/// - with the metadata cache ON, the already-open reader is stale;
/// - it is ALSO stale with the metadata cache OFF: DuckDB's external file cache
///   (`enable_external_file_cache`, on by default, which this crate does not
///   change) holds the footer bytes and validates on the very same tag. So the
///   metadata cache adds no new way to go stale — but it has the same one;
/// - a reader opened AFTER the rewrite is correct either way: both caches belong
///   to one reader's DuckDB instance. Re-opening the reader is the invalidation.
#[test]
fn an_in_place_same_size_same_second_rewrite_is_stale_with_the_cache_on() {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("inplace");
    let file = dir.join("tiles_test.parquet");
    write_head(&dir, &["r1", "r2"], "a");
    let before = std::fs::metadata(&file).unwrap();

    let cached = open(&dir, true);
    let uncached = open(&dir, false);
    let old = (strs(&["r1", "r2"]), vec![true, false]);
    assert_eq!(view(&cached, &["r1", "r5"]), old);
    assert_eq!(view(&uncached, &["r1", "r5"]), old);

    // New content, written to another directory, then copied INTO the existing
    // file (same inode), and the mtime put back to the original second.
    let other = scratch("inplace-new");
    write_head(&other, &["r5", "r6"], "b");
    let new_bytes = std::fs::read(other.join("tiles_test.parquet")).unwrap();
    assert_eq!(new_bytes.len() as u64, before.len(), "same size");
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        f.write_all(&new_bytes).unwrap();
        f.set_modified(before.modified().unwrap()).unwrap();
        f.sync_all().unwrap();
    }
    let after = std::fs::metadata(&file).unwrap();
    assert_eq!(
        (before.dev(), before.ino(), before.len(), before.mtime()),
        (after.dev(), after.ino(), after.len(), after.mtime()),
        "everything DuckDB's version tag is made of is unchanged"
    );
    assert_ne!(std::fs::read(&file).unwrap().len(), 0);

    let new = (strs(&["r5", "r6"]), vec![false, true]);
    // Opened afterwards: correct, cache on or off.
    assert_eq!(
        view(&open(&dir, true), &["r1", "r5"]),
        new,
        "cache on, opened afterwards"
    );
    assert_eq!(
        view(&open(&dir, false), &["r1", "r5"]),
        new,
        "cache off, opened afterwards"
    );

    // Already open: the unpruned scan reads the new rows, but the predicate read
    // prunes on the STALE statistics and loses r5 — with the metadata cache on,
    // and equally with it off (the external file cache's footer bytes).
    for (label, duck) in [
        ("metadata cache on", &cached),
        ("metadata cache off", &uncached),
    ] {
        let (ids, found) = view(duck, &["r1", "r5"]);
        assert_eq!(
            ids,
            strs(&["r5", "r6"]),
            "{label}: data pages are read fresh"
        );
        assert_eq!(
            found,
            vec![false, false],
            "{label}: STALE is the known behaviour — r5 is in the file but the cached \
             footer's min/max says it cannot be. If this now reads [false, true], DuckDB \
             validates on more than (dev, inode, size, mtime second) and \
             DEFAULT_PARQUET_METADATA_CACHE can be reconsidered."
        );
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
//! Size and read cost of `concept_labels.parquet` in a head.
//!
//! ```bash
//! cargo run --release -j2 -p ros-madair-duck --example labels_bench -- <head_dir> [overlay_dir…]
//! ```
//!
//! Prints the file's size, rows, row groups and compression, then — through the
//! `concept_labels` view of a reader opened with `open_layers` — the time to
//! list the collections and to load each collection's rows (first call and the
//! median of ten more). With overlay directories the view is the layered
//! composition, so the same figures show what the composition costs.
//!
//! `labels_bench --make-overlay <head_dir> <overlay_dir>` first writes a
//! synonym overlay to measure that with: a directory holding only a
//! `concept_labels.parquet` with one `hidden` row (the preferred label
//! reversed) for every tenth concept of the head, and one corrected `pref` row.
//! `labels_bench --explain <head_dir> [overlay_dir…]` prints the plan of a
//! one-collection read over the composed view.

use std::path::Path;
use std::time::Instant;

use ros_madair_duck::DuckReader;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--make-overlay") {
        let (head, overlay) = (Path::new(&args[1]), Path::new(&args[2]));
        std::fs::create_dir_all(overlay).unwrap();
        let n = duckdb::Connection::open_in_memory()
            .unwrap()
            .execute(
                &format!(
                    "COPY (
                       SELECT concept_id, collection_id, lang, kind, text FROM (
                         SELECT concept_id, collection_id, lang, 'hidden' AS kind,
                                reverse(text) AS text
                         FROM (SELECT *, row_number() OVER (ORDER BY collection_id, concept_id) AS n
                               FROM read_parquet('{src}') WHERE kind = 'pref' AND lang = 'en')
                         WHERE n % 10 = 0
                         UNION ALL
                         SELECT concept_id, collection_id, lang, 'pref', text || ' (corrected)'
                         FROM (SELECT * FROM read_parquet('{src}')
                               WHERE kind = 'pref' AND lang = 'en'
                               ORDER BY collection_id, concept_id LIMIT 1)
                       ) ORDER BY collection_id, concept_id, kind, lang, text
                     ) TO '{dst}' (FORMAT PARQUET)",
                    src = head.join("concept_labels.parquet").display(),
                    dst = overlay.join("concept_labels.parquet").display()
                ),
                [],
            )
            .unwrap();
        println!(
            "wrote {n} rows to {}",
            overlay.join("concept_labels.parquet").display()
        );
        return;
    }
    if args.is_empty() {
        eprintln!("usage: labels_bench <head_dir> [overlay_dir…]");
        std::process::exit(2);
    }
    if args.first().map(String::as_str) == Some("--explain") {
        // The plan of a one-collection read over the composed view: shows whether
        // the collection filter reaches each layer's Parquet scan.
        let files: Vec<Vec<String>> = args[1..]
            .iter()
            .map(|d| vec![format!("{d}/concept_labels.parquet")])
            .collect();
        let select = ros_madair_compile::concept_labels::concept_labels_select(&files).unwrap();
        let conn = duckdb::Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!("CREATE VIEW concept_labels AS {select};"))
            .unwrap();
        let plan: String = conn
            .query_row(
                "EXPLAIN SELECT * FROM concept_labels WHERE collection_id = 'x'",
                [],
                |r| r.get(1),
            )
            .unwrap();
        println!("{plan}");
        return;
    }
    let dirs: Vec<&Path> = args.iter().map(Path::new).collect();
    let file = dirs[0].join("concept_labels.parquet");
    let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    let catalogue = std::fs::metadata(dirs[0].join("concept_catalog.parquet"))
        .map(|m| m.len())
        .unwrap_or(0);
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let (rows, groups, compressed, uncompressed): (i64, i64, i64, i64) = conn
        .query_row(
            &format!(
                "SELECT (SELECT count(*) FROM read_parquet('{f}')), \
                        count(DISTINCT row_group_id), \
                        sum(total_compressed_size), sum(total_uncompressed_size) \
                 FROM parquet_metadata('{f}')",
                f = file.display()
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    println!("file            {}", file.display());
    println!("bytes           {bytes}   (concept_catalog.parquet: {catalogue})");
    println!("rows            {rows} in {groups} row group(s)");
    println!("column data     {compressed} compressed, {uncompressed} uncompressed");
    let mut st = conn
        .prepare(&format!(
            "SELECT kind, count(*), sum(length(text)) FROM read_parquet('{}') \
             GROUP BY kind ORDER BY kind",
            file.display()
        ))
        .unwrap();
    for row in st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .unwrap()
    {
        let (kind, n, chars) = row.unwrap();
        println!("  {kind:<10} {n:>7} rows {chars:>9} chars");
    }

    let t = Instant::now();
    let duck = DuckReader::open_layers(&dirs).expect("open_layers");
    println!("open_layers     {:.1} ms ({} layer(s))", ms(t), dirs.len());
    assert!(
        duck.has_concept_labels(),
        "no layer carries concept_labels.parquet"
    );
    let t = Instant::now();
    let collections = duck.collections().unwrap();
    println!("collections()   {:.1} ms -> {}", ms(t), collections.len());
    for c in &collections {
        let t = Instant::now();
        let first = duck.collection_labels(&c.id).unwrap();
        let first_ms = ms(t);
        let mut times: Vec<f64> = (0..10)
            .map(|_| {
                let t = Instant::now();
                let again = duck.collection_labels(&c.id).unwrap();
                assert_eq!(again.len(), first.len());
                ms(t)
            })
            .collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "collection_labels({}) [{}; {} concepts]: {} rows, first {:.1} ms, median {:.1} ms",
            c.id,
            c.label.as_deref().unwrap_or("-"),
            c.concepts,
            first.len(),
            first_ms,
            times[times.len() / 2]
        );
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The absence scan**: search every byte of a head for a set of tokens.
//!
//! A tier protects by absence, so the test of a tier is that what it excludes
//! cannot be found in what it wrote. [`scan`] looks for each token,
//! ASCII-case-insensitively, in:
//!
//! - every file and directory NAME under the head (a Hive partition directory
//!   is named after a nodegroup id);
//! - the RAW BYTES of every file (JSON, Parquet footers and uncompressed
//!   pages, anything else that sits there);
//! - every Parquet file DECODED: each column of each row cast to text (the
//!   stores are compressed, so a stored string need not be in the raw bytes),
//!   the column names, and the key-value footer metadata.
//!
//! Tokens must be ASCII. Use single lower-case words or whole ids: the text
//! index stores folded tokens, so a phrase is not findable there but each of
//! its words is.
//!
//! Include with `#[path = "support/absence_scan.rs"] mod absence_scan;`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Where a token was found: the file (relative to the head, `/`-separated) and
/// the place in it — `name`, `raw bytes`, `column <c>`, `column name`,
/// `footer metadata`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub file: String,
    pub place: String,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]", self.file, self.place)
    }
}

/// Every place each token occurs, keyed by token (lower-cased). A token that
/// is nowhere has no entry.
pub type Hits = BTreeMap<String, BTreeSet<Place>>;

fn walk(dir: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            dirs.push(p.clone());
            walk(&p, files, dirs);
        } else {
            files.push(p);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Search the head at `head` for every token of `tokens`. See the module docs
/// for what is searched.
pub fn scan(head: &Path, tokens: &[&str]) -> Hits {
    let tokens: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    assert!(tokens
        .iter()
        .all(|t| t.is_ascii() && !t.is_empty() && !t.contains('\'')));
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    walk(head, &mut files, &mut dirs);
    files.sort();
    let rel = |p: &Path| {
        p.strip_prefix(head)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut hits = Hits::new();
    let mut hit = |token: &str, file: &str, place: String| {
        hits.entry(token.to_string()).or_default().insert(Place {
            file: file.to_string(),
            place,
        });
    };

    // Names: every path component under the head, directories included.
    for p in dirs.iter().chain(files.iter()) {
        let name = rel(p);
        let folded = name.to_ascii_lowercase();
        for t in &tokens {
            if folded.contains(t.as_str()) {
                hit(t, &name, "name".into());
            }
        }
    }

    let conn = duckdb::Connection::open_in_memory().unwrap();
    for f in &files {
        let name = rel(f);
        // Raw bytes.
        let bytes = std::fs::read(f).unwrap().to_ascii_lowercase();
        for t in &tokens {
            if contains(&bytes, t.as_bytes()) {
                hit(t, &name, "raw bytes".into());
            }
        }
        if f.extension().and_then(|e| e.to_str()) != Some("parquet") {
            continue;
        }
        // Decoded: the file alone (no Hive columns from its path).
        let src = format!(
            "read_parquet('{}', hive_partitioning = false)",
            f.display().to_string().replace('\'', "''")
        );
        let columns: Vec<String> = {
            let mut st = conn
                .prepare(&format!("DESCRIBE SELECT * FROM {src}"))
                .unwrap();
            st.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|c| c.unwrap())
                .collect()
        };
        for c in &columns {
            let folded = c.to_ascii_lowercase();
            for t in &tokens {
                if folded.contains(t.as_str()) {
                    hit(t, &name, "column name".into());
                }
            }
            let counts: Vec<String> = tokens
                .iter()
                .map(|t| format!("coalesce(sum(contains(x, '{t}')::INT), 0)"))
                .collect();
            let sql = format!(
                "SELECT {} FROM (SELECT lower(CAST(\"{}\" AS VARCHAR)) AS x FROM {src})",
                counts.join(", "),
                c.replace('"', "\"\"")
            );
            let found: Vec<i64> = conn
                .query_row(&sql, [], |r| {
                    (0..tokens.len()).map(|i| r.get::<_, i64>(i)).collect()
                })
                .unwrap();
            for (t, n) in tokens.iter().zip(found) {
                if n > 0 {
                    hit(t, &name, format!("column {c}"));
                }
            }
        }
        // Key-value footer metadata (keys and values are BLOBs).
        let kv: Vec<(Vec<u8>, Vec<u8>)> = {
            let mut st = conn
                .prepare(&format!(
                    "SELECT key, value FROM parquet_kv_metadata('{}')",
                    f.display().to_string().replace('\'', "''")
                ))
                .unwrap();
            st.query_map([], |r| {
                Ok((
                    r.get::<_, Option<Vec<u8>>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default(),
                ))
            })
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
        };
        for (k, v) in kv {
            let (k, v) = (k.to_ascii_lowercase(), v.to_ascii_lowercase());
            for t in &tokens {
                if contains(&k, t.as_bytes()) || contains(&v, t.as_bytes()) {
                    hit(t, &name, "footer metadata".into());
                }
            }
        }
    }
    hits
}

/// The hits as a table, one line per (token, place), for a failure message.
pub fn table(hits: &Hits, describe: &dyn Fn(&str) -> String) -> String {
    let mut out = String::new();
    for (token, places) in hits {
        for p in places {
            out.push_str(&format!("  {:<44} {:<40} {p}\n", describe(token), token));
        }
    }
    out
}

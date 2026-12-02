// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emit stage's memory settings, and what an emit says when it still runs
//! out.
//!
//! The emitter stages every row in a file-backed DuckDB database and writes each
//! store with one `COPY (… ORDER BY …)`. DuckDB caps its buffer pool at
//! `memory_limit` and spills sorts, joins and aggregations to `temp_directory`,
//! so an emit is bounded by the limit rather than by the corpus — provided the
//! limit is large enough for what cannot spill. Three things decide that, and
//! this module owns all three:
//!
//! * **The limit** ([`MEMORY_LIMIT_ENV`], CLI `--memory-limit`). Default
//!   [`default_memory_limit`].
//! * **The thread count** ([`THREADS_ENV`], CLI `--threads`). Every DuckDB
//!   worker pins its own buffers (sort runs, hash-table partitions, Parquet
//!   write buffers), and those cannot be spilled while the worker runs: the
//!   unspillable floor of a statement grows with the thread count. Left at
//!   DuckDB's default (one per core) a 512 MB limit shared by 20 workers is
//!   25 MB each, which is what failed. So, unless set, the thread count follows
//!   the limit: one worker per [`BYTES_PER_THREAD`], at least 2, at most the
//!   machine's cores. The bytes written do not depend on it (>= 2; see
//!   `TileStage::write_model`).
//! * **Where the spill goes** ([`TEMP_DIR_ENV`], CLI `--temp-dir`). By default
//!   the stage database and DuckDB's spill files live in `<out>/.rmstage`. If
//!   the output directory is on tmpfs both are held in RAM — outside DuckDB's
//!   accounting — so "spilling" frees nothing. `--temp-dir` moves both to a
//!   directory on a real disk.
//!
//! * **Wide rows** ([`threads_for_rows`]). A `COPY (… ORDER BY …)` is two
//!   blocking operators, the sort and the ordered Parquet writer, and each
//!   worker holds about two of the sort's output batches (122,880 rows each)
//!   pinned between them. That is nothing for an edge row and a great deal for
//!   a tile row carrying the render cache: at 1 KB a row it is ~250 MB per
//!   worker, whatever the corpus size (measured: 2 GB of 1 KB rows sorts alone
//!   in 256 MB, and as a sorted `COPY` needs ~0.6 GB at 2 threads, ~1 GB at 4,
//!   more than 1 GB at 8). So the stores with wide rows (tiles, the entry
//!   table, the grid) are written with as many workers as their mean row width
//!   allows, down to 2.
//!
//! What DuckDB's limit does NOT cover: the Parquet writer's row-group buffers,
//! allocator overhead, and everything the emitter holds in Rust (the parsed
//! input, the link-title registry of the render cache). Resident memory is
//! therefore above the limit; see `README.md` ("Emit memory") for measurements.

use std::path::{Path, PathBuf};

use duckdb::Connection;

use crate::EmitError;

/// DuckDB `memory_limit` for the stage (any DuckDB size literal, e.g. `2GB`).
pub const MEMORY_LIMIT_ENV: &str = "ROS_MADAIR_EMIT_MEMORY_LIMIT";
/// DuckDB worker threads for the stage (clamped to >= 2).
pub const THREADS_ENV: &str = "ROS_MADAIR_EMIT_THREADS";
/// Directory for the stage database and DuckDB's spill files.
pub const TEMP_DIR_ENV: &str = "ROS_MADAIR_EMIT_TEMP_DIR";
/// DuckDB `max_temp_directory_size` (default: DuckDB's, 90% of the free space
/// on the spill directory's filesystem).
pub const MAX_TEMP_SIZE_ENV: &str = "ROS_MADAIR_EMIT_MAX_TEMP_SIZE";

/// The floor of the default limit, and the default wherever the machine's
/// memory cannot be read.
pub const MEMORY_LIMIT_FLOOR: u64 = 512_000_000;
/// The cap of the default limit. More than this buys no time on the corpora
/// measured (see `README.md`); a larger emit asks for it with `--memory-limit`.
pub const MEMORY_LIMIT_CAP: u64 = 2_000_000_000;
/// The default limit is the machine's memory divided by this, within
/// [`MEMORY_LIMIT_FLOOR`]..=[`MEMORY_LIMIT_CAP`].
pub const MEMORY_LIMIT_DIVISOR: u64 = 8;
/// One DuckDB worker per this many bytes of limit (DuckDB's own guidance is at
/// least 125 MB per thread), unless [`THREADS_ENV`] says otherwise.
pub const BYTES_PER_THREAD: u64 = 125_000_000;

/// The machine's memory, in bytes: the smaller of physical RAM and a cgroup
/// limit, where either can be read (Linux and Android). `None` elsewhere.
pub fn system_memory_bytes() -> Option<u64> {
    let total = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
        s.lines().find_map(|l| {
            let kb = l.strip_prefix("MemTotal:")?.trim().strip_suffix("kB")?;
            kb.trim().parse::<u64>().ok().map(|kb| kb * 1024)
        })
    });
    let cgroup = [
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ]
    .iter()
    .filter_map(|p| std::fs::read_to_string(p).ok())
    .filter_map(|s| s.trim().parse::<u64>().ok())
    // An unlimited v1 cgroup reports a huge page-rounded number.
    .filter(|&b| b > 0 && b < (1 << 60))
    .min();
    match (total, cgroup) {
        (Some(t), Some(c)) => Some(t.min(c)),
        (t, c) => t.or(c),
    }
}

/// The default limit for a machine with `system` bytes of memory: an eighth of
/// it, no less than 512 MB and no more than 2 GB; 512 MB when unknown.
pub fn default_memory_limit_for(system: Option<u64>) -> u64 {
    match system {
        Some(b) => (b / MEMORY_LIMIT_DIVISOR).clamp(MEMORY_LIMIT_FLOOR, MEMORY_LIMIT_CAP),
        None => MEMORY_LIMIT_FLOOR,
    }
}

/// The default DuckDB memory limit on this machine, as a DuckDB size literal.
pub fn default_memory_limit() -> String {
    format!(
        "{}MB",
        default_memory_limit_for(system_memory_bytes()) / 1_000_000
    )
}

/// Parse a DuckDB size literal (`512MB`, `2 GiB`, `1.5gb`, `800000000`) to
/// bytes. `None` for anything else (a percentage, a typo) — DuckDB is then the
/// judge of whether it is valid.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f64 = num.parse().ok()?;
    let mult: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" | "byte" | "bytes" => 1.0,
        "kb" | "k" => 1e3,
        "mb" | "m" => 1e6,
        "gb" | "g" => 1e9,
        "tb" | "t" => 1e12,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then_some((n * mult) as u64)
}

/// The worker count for a limit of `limit` bytes on a machine with `cores`:
/// one per [`BYTES_PER_THREAD`], at least 2 (a 1-thread `COPY` cuts Parquet row
/// groups differently — see `TileStage::new`), at most `cores` (but never
/// below 2).
pub fn threads_for(limit: u64, cores: usize) -> usize {
    ((limit / BYTES_PER_THREAD) as usize).clamp(2, cores.max(2))
}

/// Rows in one output batch of DuckDB's sort (its fixed partition size, and
/// the size of a table row group).
pub const SORT_BATCH_ROWS: u64 = 122_880;
/// Memory a stage statement needs whatever its rows (catalogue, scan buffers).
const BASE_BYTES: u64 = 64_000_000;

/// What one worker of a sorted `COPY` pins for rows of `row_bytes`: two sort
/// batches, plus a quarter for block granularity and the string heap.
pub fn sorted_copy_bytes_per_thread(row_bytes: u64) -> u64 {
    2 * SORT_BATCH_ROWS * row_bytes.max(1) * 5 / 4
}

/// The limit a sorted `COPY` of `rows` rows of `row_bytes` needs at the
/// 2-thread floor: four batches' worth, or the whole store if it is smaller.
pub fn sorted_copy_floor(row_bytes: u64, rows: u64) -> u64 {
    let held = rows.min(4 * SORT_BATCH_ROWS);
    BASE_BYTES + held * row_bytes.max(1) * 5 / 4
}

/// The worker count for a sorted `COPY` of rows averaging `row_bytes` under a
/// limit of `limit` bytes: as many as fit ([`sorted_copy_bytes_per_thread`]),
/// at least 2, at most `max_threads` (the stage's setting).
pub fn threads_for_rows(limit: u64, row_bytes: u64, max_threads: usize) -> usize {
    let fit = limit.saturating_sub(BASE_BYTES) / sorted_copy_bytes_per_thread(row_bytes);
    (fit as usize).clamp(2, max_threads.max(2))
}

/// The stage's settings, read from the environment (the CLI flags set it).
#[derive(Debug, Clone, PartialEq)]
pub struct StageSettings {
    /// DuckDB `memory_limit`, as given or defaulted.
    pub memory_limit: String,
    /// Whether [`Self::memory_limit`] is the default.
    pub memory_limit_is_default: bool,
    /// DuckDB `threads`: as given (clamped to >= 2), or derived from the limit.
    /// `None` only when the limit could not be parsed (DuckDB then decides).
    pub threads: Option<usize>,
    /// Where the stage database and spill files go, when not beside the output.
    pub temp_dir: Option<PathBuf>,
    /// DuckDB `max_temp_directory_size`, when set.
    pub max_temp_size: Option<String>,
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl StageSettings {
    pub fn from_env() -> Self {
        let given = env_nonempty(MEMORY_LIMIT_ENV);
        let memory_limit_is_default = given.is_none();
        let memory_limit = given.unwrap_or_else(default_memory_limit);
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        let threads = match env_nonempty(THREADS_ENV).and_then(|t| t.parse::<usize>().ok()) {
            Some(t) => Some(t.max(2)),
            None => parse_size(&memory_limit).map(|b| threads_for(b, cores)),
        };
        Self {
            memory_limit,
            memory_limit_is_default,
            threads,
            temp_dir: env_nonempty(TEMP_DIR_ENV).map(PathBuf::from),
            max_temp_size: env_nonempty(MAX_TEMP_SIZE_ENV),
        }
    }

    /// The scratch directory for a stage whose default place is `beside`
    /// (`<out>/.rmstage`): `beside` itself, or — with a temp dir — a directory
    /// of its own under it, unique to this process and stage.
    pub(crate) fn scratch(&self, beside: &Path) -> PathBuf {
        match &self.temp_dir {
            None => beside.to_path_buf(),
            Some(dir) => {
                use std::sync::atomic::{AtomicU64, Ordering};
                static N: AtomicU64 = AtomicU64::new(0);
                dir.join(format!(
                    "rmstage-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ))
            }
        }
    }

    /// The `SET` statements for a fresh stage connection.
    pub(crate) fn pragmas(&self, scratch: &Path) -> String {
        let lit = |s: &str| s.replace('\'', "''");
        let mut sql = format!(
            "SET temp_directory='{}';\nSET memory_limit='{}';\n",
            lit(&scratch.display().to_string()),
            lit(&self.memory_limit)
        );
        if let Some(t) = self.threads {
            sql.push_str(&format!("SET threads={t};\n"));
        }
        if let Some(m) = &self.max_temp_size {
            sql.push_str(&format!("SET max_temp_directory_size='{}';\n", lit(m)));
        }
        sql
    }
}

/// The filesystem type `path` (or its nearest existing ancestor) is mounted
/// from, where that can be read (Linux/Android: `/proc/self/mountinfo`).
pub fn filesystem_type(path: &Path) -> Option<String> {
    let mut probe = path;
    let canon = loop {
        if let Ok(c) = probe.canonicalize() {
            break c;
        }
        probe = probe.parent()?;
    };
    let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut best: Option<(usize, String)> = None;
    for line in info.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let Some(mount) = left.split(' ').nth(4) else {
            continue;
        };
        let Some(fstype) = right.split(' ').next() else {
            continue;
        };
        // mountinfo escapes space, tab, newline and backslash as octal.
        let mount = mount
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        if canon.starts_with(Path::new(&mount)) {
            let len = mount.len();
            // Later lines shadow earlier ones mounted at the same point.
            if best.as_ref().is_none_or(|(l, _)| len >= *l) {
                best = Some((len, fstype.to_string()));
            }
        }
    }
    best.map(|(_, t)| t)
}

/// Whether `path` is on a filesystem held in RAM (so files there are not a
/// spill: they count against memory).
pub fn is_ram_backed(path: &Path) -> bool {
    matches!(filesystem_type(path).as_deref(), Some("tmpfs" | "ramfs"))
}

/// An emit ran out of memory (or of spill space). `Display` is the whole story
/// in one message: the stage, the settings in force, and what to change.
#[derive(Debug, Clone)]
pub struct EmitOutOfMemory {
    /// What was being written (`tiles`, `relationship summary`, …).
    pub stage: String,
    /// The DuckDB memory limit in force.
    pub memory_limit: String,
    /// Whether that limit was the default.
    pub memory_limit_is_default: bool,
    /// DuckDB worker threads the statement was first run with.
    pub threads: Option<usize>,
    /// Whether the statement was retried at 2 threads before giving up.
    pub retried_at_two_threads: bool,
    /// The stage/spill directory.
    pub temp_dir: String,
    /// Whether that directory is on tmpfs/ramfs.
    pub temp_dir_ram_backed: bool,
    /// Whether DuckDB ran out of spill space (`max_temp_directory_size`)
    /// rather than of memory.
    pub temp_space_exhausted: bool,
    /// The row count and mean row width of the store being written, where the
    /// emitter measured them (the wide stores: tiles, entry table, grid).
    pub rows: Option<(u64, u64)>,
    /// The first line of DuckDB's own error.
    pub detail: String,
}

impl std::fmt::Display for EmitOutOfMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let threads = match self.threads {
            Some(t) => format!("{t} threads"),
            None => "DuckDB's default threads".to_string(),
        };
        let retried = if self.retried_at_two_threads {
            ", retried at 2 threads"
        } else {
            ""
        };
        let default = if self.memory_limit_is_default {
            " (the default)"
        } else {
            ""
        };
        let ram = if self.temp_dir_ram_backed {
            " — which is on tmpfs, so the stage and its spill files are held in RAM"
        } else {
            ""
        };
        if self.temp_space_exhausted {
            write!(
                f,
                "out of spill space writing the {stage}: DuckDB memory limit {limit}{default}, \
                 {threads}{retried}; spill directory {dir}{ram}. Point --temp-dir (or \
                 {TEMP_DIR_ENV}) at a directory on a disk with more free space, raise \
                 --max-temp-size (or {MAX_TEMP_SIZE_ENV}), or raise --memory-limit (or \
                 {MEMORY_LIMIT_ENV}) so less is spilled.",
                stage = self.stage,
                limit = self.memory_limit,
                dir = self.temp_dir,
            )?;
        } else {
            write!(
                f,
                "out of memory writing the {stage}: DuckDB memory limit {limit}{default}, \
                 {threads}{retried}; spill directory {dir}{ram}. Raise the limit with \
                 --memory-limit SIZE (or {MEMORY_LIMIT_ENV}), e.g. --memory-limit {suggest}",
                stage = self.stage,
                limit = self.memory_limit,
                dir = self.temp_dir,
                suggest = suggest_limit(&self.memory_limit, self.rows),
            )?;
            if let Some((rows, w)) = self.rows {
                write!(
                    f,
                    " (this store has {rows} rows averaging {w} bytes, and writing them sorted \
                     takes about {} MB at 2 threads; --no-render-cache and \
                     --partition-by-nodegroup make tile rows and sorts smaller)",
                    sorted_copy_floor(w, rows) / 1_000_000
                )?;
            }
            if self.temp_dir_ram_backed {
                write!(
                    f,
                    "; and put the stage on a real disk with --temp-dir DIR (or {TEMP_DIR_ENV})."
                )?;
            } else {
                write!(
                    f,
                    "; --temp-dir DIR (or {TEMP_DIR_ENV}) moves the stage and spill files to \
                     another disk."
                )?;
            }
        }
        write!(f, " DuckDB said: {}", self.detail)
    }
}

impl std::error::Error for EmitOutOfMemory {}

/// A limit to suggest in place of `current`: half as much again as a sorted
/// write of the measured rows needs, where they were measured, else four times
/// the current one; never less than double it. Rounded to a size one would type.
fn suggest_limit(current: &str, rows: Option<(u64, u64)>) -> String {
    const MB: u64 = 1_000_000;
    let current = parse_size(current).unwrap_or(0);
    let target = match rows {
        Some((n, w)) => sorted_copy_floor(w, n) * 3 / 2,
        None => current.saturating_mul(4).max(1000 * MB),
    }
    .max(current.saturating_mul(2));
    if target < 1000 * MB {
        format!("{}MB", target.div_ceil(256 * MB) * 256)
    } else {
        // 1,024 MB to the "GB", so four times 512MB reads 2GB and not 3GB.
        format!("{}GB", target.div_ceil(1024 * MB))
    }
}

/// DuckDB's out-of-memory failures. A statement's carries the `Out of Memory
/// Error` prefix; an appender's commit loses it (`Failed to append: Failed to
/// commit: failed to pin block of size … (5.4 MiB/5.7 MiB used)`), so the
/// buffer manager's own phrases are matched too.
const OOM_PHRASES: &[&str] = &[
    "Out of Memory",
    "failed to pin block",
    "could not allocate block",
    "failed to allocate data",
    "failed to offload data block",
];

fn is_oom(msg: &str) -> bool {
    OOM_PHRASES.iter().any(|p| msg.contains(p))
}

/// The line of a DuckDB error that says what happened (not its advice).
fn oom_line(msg: &str) -> String {
    msg.lines()
        .find(|l| is_oom(l))
        .or_else(|| msg.lines().next())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn is_temp_exhausted(msg: &str) -> bool {
    msg.contains("max_temp_directory_size") || msg.contains("No space left on device")
}

fn current_threads(conn: &Connection) -> Option<usize> {
    conn.query_row("SELECT current_setting('threads')::BIGINT", [], |r| {
        r.get::<_, i64>(0)
    })
    .ok()
    .map(|t| t.max(0) as usize)
}

/// DuckDB's memory limit in force on `conn`, in bytes.
fn current_limit(conn: &Connection) -> Option<u64> {
    conn.query_row("SELECT current_setting('memory_limit')", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|s| parse_size(&s))
}

fn out_of_memory(
    conn: &Connection,
    stage: &str,
    msg: &str,
    threads: Option<usize>,
    retried: bool,
) -> EmitOutOfMemory {
    let settings = StageSettings::from_env();
    let temp_dir: String = conn
        .query_row("SELECT current_setting('temp_directory')", [], |r| r.get(0))
        .unwrap_or_default();
    EmitOutOfMemory {
        stage: stage.to_string(),
        memory_limit: settings.memory_limit,
        memory_limit_is_default: settings.memory_limit_is_default,
        threads,
        retried_at_two_threads: retried,
        temp_dir_ram_backed: is_ram_backed(Path::new(&temp_dir)),
        temp_dir,
        temp_space_exhausted: is_temp_exhausted(msg),
        rows: None,
        detail: oom_line(msg),
    }
}

/// Run one stage statement (`sql`, writing the `stage` named for the error).
///
/// An out-of-memory failure above 2 threads is retried ONCE at 2 — the
/// emitter's floor, and the setting with the smallest unspillable footprint —
/// after `reset` clears whatever the failed attempt left behind. The bytes a
/// `COPY` writes do not depend on the thread count (>= 2), so the retry cannot
/// change the head; it trades time for fitting. A failure that is still out of
/// memory is returned as [`EmitOutOfMemory`]; any other failure as
/// `duckdb <stage>: <error>`.
pub(crate) fn run_with(
    conn: &Connection,
    stage: &str,
    sql: &str,
    reset: &dyn Fn(),
) -> Result<(), EmitError> {
    let first = match conn.execute_batch(sql) {
        Ok(()) => return Ok(()),
        Err(e) => e.to_string(),
    };
    if !is_oom(&first) {
        return Err(format!("duckdb {stage}: {first}").into());
    }
    let threads = current_threads(conn);
    if is_temp_exhausted(&first) || threads.is_none_or(|t| t <= 2) {
        return Err(Box::new(out_of_memory(conn, stage, &first, threads, false)));
    }
    let threads = threads.unwrap_or(2);
    eprintln!(
        "ros-madair-emit: out of memory writing the {stage} at {threads} threads; retrying at 2 \
         (raise --memory-limit to keep it parallel)"
    );
    reset();
    conn.execute_batch("SET threads=2;")
        .map_err(|e| format!("duckdb threads: {e}"))?;
    let retried = conn.execute_batch(sql).map_err(|e| e.to_string());
    let failure = retried.err().map(|msg| -> EmitError {
        if is_oom(&msg) {
            Box::new(out_of_memory(conn, stage, &msg, Some(threads), true))
        } else {
            format!("duckdb {stage}, retried at 2 threads: {msg}").into()
        }
    });
    conn.execute_batch(&format!("SET threads={threads};"))
        .map_err(|e| format!("duckdb threads: {e}"))?;
    failure.map_or(Ok(()), Err)
}

/// [`run_with`] for a statement that needs no clean-up before a retry (a
/// single-file `COPY` or a `CREATE OR REPLACE TABLE` starts over by itself).
pub(crate) fn run(conn: &Connection, stage: &str, sql: &str) -> Result<(), EmitError> {
    run_with(conn, stage, sql, &|| {})
}

/// [`run`] for a sorted `COPY` of a store of `rows` rows averaging `row_bytes`: run
/// with [`threads_for_rows`] workers (never more than the stage's setting),
/// then put the setting back. An out-of-memory failure carries the row width,
/// so the message can say what the write needs.
pub(crate) fn run_wide(
    conn: &Connection,
    stage: &str,
    sql: &str,
    (rows, row_bytes): (u64, u64),
) -> Result<(), EmitError> {
    let configured = current_threads(conn);
    let fitted = match (configured, current_limit(conn)) {
        (Some(c), Some(limit)) => Some(threads_for_rows(limit, row_bytes, c)).filter(|&t| t < c),
        _ => None,
    };
    if let Some(t) = fitted {
        conn.execute_batch(&format!("SET threads={t};"))
            .map_err(|e| format!("duckdb threads: {e}"))?;
    }
    let result = run(conn, stage, sql).map_err(|e| match e.downcast::<EmitOutOfMemory>() {
        Ok(mut oom) => {
            oom.rows = Some((rows, row_bytes));
            oom as EmitError
        }
        Err(other) => other,
    });
    if let (Some(_), Some(c)) = (fitted, configured) {
        conn.execute_batch(&format!("SET threads={c};"))
            .map_err(|e| format!("duckdb threads: {e}"))?;
    }
    result
}

/// The row count and mean row width of a wide store, from `sql` (one row:
/// `count(*)`, then the mean bytes of its variable-width columns) plus `fixed`
/// bytes for the rest of the row.
pub(crate) fn wide_rows(conn: &Connection, sql: &str, fixed: u64) -> (u64, u64) {
    let (rows, mean) = conn
        .query_row(sql, [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<f64>>(1)?))
        })
        .unwrap_or((0, None));
    (
        rows.max(0) as u64,
        fixed + mean.unwrap_or(0.0).max(0.0) as u64,
    )
}

/// Turn a raw DuckDB out-of-memory error that escaped [`run`] (the ingest's
/// appenders, a count) into an [`EmitOutOfMemory`] naming `stage`. Anything
/// else passes through unchanged.
pub(crate) fn explain(e: EmitError, stage: &str, scratch: &Path) -> EmitError {
    if e.downcast_ref::<EmitOutOfMemory>().is_some() {
        return e;
    }
    let msg = e.to_string();
    if !is_oom(&msg) {
        return e;
    }
    let settings = StageSettings::from_env();
    Box::new(EmitOutOfMemory {
        stage: stage.to_string(),
        memory_limit: settings.memory_limit,
        memory_limit_is_default: settings.memory_limit_is_default,
        threads: settings.threads,
        retried_at_two_threads: false,
        temp_dir: scratch.display().to_string(),
        temp_dir_ram_backed: is_ram_backed(scratch),
        temp_space_exhausted: is_temp_exhausted(&msg),
        rows: None,
        detail: oom_line(&msg),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse_like_duckdb() {
        assert_eq!(parse_size("512MB"), Some(512_000_000));
        assert_eq!(parse_size("2 GiB"), Some(2 * 1024 * 1024 * 1024));
        assert_eq!(parse_size("1.5gb"), Some(1_500_000_000));
        assert_eq!(parse_size("800000000"), Some(800_000_000));
        assert_eq!(parse_size("80%"), None);
        assert_eq!(parse_size("lots"), None);
    }

    #[test]
    fn default_limit_is_an_eighth_within_floor_and_cap() {
        let gb = 1_000_000_000u64;
        assert_eq!(default_memory_limit_for(None), MEMORY_LIMIT_FLOOR);
        assert_eq!(default_memory_limit_for(Some(2 * gb)), MEMORY_LIMIT_FLOOR);
        assert_eq!(default_memory_limit_for(Some(8 * gb)), gb);
        assert_eq!(default_memory_limit_for(Some(64 * gb)), MEMORY_LIMIT_CAP);
    }

    #[test]
    fn threads_follow_the_limit() {
        assert_eq!(threads_for(512_000_000, 20), 4);
        assert_eq!(threads_for(100_000_000, 20), 2);
        assert_eq!(threads_for(2_000_000_000, 20), 16);
        assert_eq!(threads_for(12_000_000_000, 20), 20);
        assert_eq!(threads_for(12_000_000_000, 1), 2);
    }

    #[test]
    fn the_suggested_limit_follows_what_was_measured() {
        // Measured rows: half as much again as the floor (223 MB -> 335 -> 512MB).
        assert_eq!(suggest_limit("128MB", Some((76_760, 1665))), "512MB");
        assert_eq!(suggest_limit("512MB", Some((1_000_000, 1300))), "2GB");
        // Nothing measured: four times the limit, at least 1 GB.
        assert_eq!(suggest_limit("512MB", None), "2GB");
        assert_eq!(suggest_limit("6MB", None), "1GB");
        assert_eq!(suggest_limit("2GB", None), "8GB");
        // Never less than double, even when the estimate says it should fit.
        assert_eq!(suggest_limit("2GB", Some((10, 100))), "4GB");
    }

    #[test]
    fn wide_rows_get_fewer_threads() {
        let mb = 1_000_000u64;
        // Edge-like rows: the stage's setting stands.
        assert_eq!(threads_for_rows(512 * mb, 150, 4), 4);
        // 1 KB rows: ~307 MB a worker (measured: ~0.6 GB at 2, ~1 GB at 4).
        assert_eq!(threads_for_rows(512 * mb, 1024, 4), 2);
        assert_eq!(threads_for_rows(1000 * mb, 1024, 8), 2);
        assert_eq!(threads_for_rows(1400 * mb, 1024, 8), 4);
        assert_eq!(threads_for_rows(4000 * mb, 1024, 16), 12);
        // Never below the 2-thread floor, never above the setting.
        assert_eq!(threads_for_rows(64 * mb, 100_000, 16), 2);
        assert_eq!(threads_for_rows(64_000 * mb, 10, 3), 3);
        // The floor is four batches' worth, or the whole store if smaller
        // (measured: 76,760 rows of 1,665 bytes fit in 256 MB and not in 192).
        assert_eq!(sorted_copy_floor(1024, 2_000_000) / mb, 693);
        assert_eq!(sorted_copy_floor(1665, 76_760) / mb, 223);
    }

    #[test]
    fn the_message_names_stage_limit_flags_and_temp_dir() {
        let e = EmitOutOfMemory {
            stage: "tiles".into(),
            memory_limit: "512MB".into(),
            memory_limit_is_default: true,
            threads: Some(2),
            retried_at_two_threads: true,
            temp_dir: "/dev/shm/out/.rmstage".into(),
            temp_dir_ram_backed: true,
            temp_space_exhausted: false,
            rows: Some((1_000_000, 1300)),
            detail: "Out of Memory Error: could not allocate block".into(),
        };
        let s = e.to_string();
        assert!(!s.contains('\n'), "one line: {s}");
        for needle in [
            "out of memory writing the tiles",
            "512MB (the default)",
            "retried at 2 threads",
            "--memory-limit 2GB",
            "1000000 rows averaging 1300 bytes",
            "about 862 MB at 2 threads",
            MEMORY_LIMIT_ENV,
            "/dev/shm/out/.rmstage",
            "tmpfs",
            "--temp-dir",
            TEMP_DIR_ENV,
            "DuckDB said: Out of Memory Error",
        ] {
            assert!(s.contains(needle), "missing {needle:?} in: {s}");
        }
    }
}

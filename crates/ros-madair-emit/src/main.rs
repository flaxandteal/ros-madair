// SPDX-License-Identifier: AGPL-3.0-or-later
//! CLI: ros-madair-emit <data_dir> <out_dir> [--base-uri URI]
//!
//! data_dir layout (AlizarinProvider/Clódóir convention):
//!   graphs/*.json          {"graph": [...]} resource models
//!   resources/**/*.json    business data
//!   vocabularies/*.xml     SKOS (optional)
//!
//! Compiles the data_dir into the DuckDB+Parquet substrate — `tiles_*.parquet`,
//! `edges_*.parquet`, `concept_catalog.parquet`, and a self-describing
//! `manifest.json`. The `sign`/`verify`/`pubkey` subcommands attest the emitted
//! snapshot over its manifest `snapshot_id` (storage-agnostic — the same digest
//! the reader trusts).

use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: ros-madair-emit <data_dir> <out_dir> [--base-uri URI] \
                     [--partition-by-nodegroup] [--no-render-cache] [--zstd] [--no-concept-labels] \
                     [--memory-limit SIZE] [--threads N] [--temp-dir DIR] [--max-temp-size SIZE] \
                     [--vectors-model MODEL_DIR [--vectors-threads N]] \
                     [--text-index] [--text-fields ALIAS,ALIAS...] [--text-all-strings] \
                     [--compose edit|contribute] \
                     [--tier NAME [--exclude-nodegroup NG]... [--exclude-model GRAPHID]... \
                     [--include-resources IDS_FILE]] \
                     [--owner-name NAME] [--owner-colour HEX] [--as-of RFC3339] \
                     [--freshness-window-secs N] \
                     [--layer-role {open|closed} --layer-owner ID --layer-model NAME \
                     [--closed-existence {schema|existence}] \
                     [--closed-distribution {on_phone|needs_signal}] \
                     [--closed-window-secs N] [--closed-grant ROLE]... \
                     [--closed-approver LABEL] [--closed-reason TEXT]... \
                     [--closed-friction-reason] [--closed-friction-hold]]\n\
                     \x20      ros-madair-emit tier-graph <graph.json> <out.json> \
                     [--exclude-nodegroup NG]... [--exclude-model GRAPHID]...";

/// The part of `--help` that the one-line usage cannot carry: what the memory
/// flags do, with the defaults in force on this machine.
fn help_text() -> String {
    use ros_madair_emit::memory as m;
    let s = m::StageSettings::from_env();
    let threads = match s.threads {
        Some(t) => t.to_string(),
        None => "DuckDB's default".to_string(),
    };
    format!(
        "Subcommands:\n\
         \x20 sign <dir> <key_path> [--role derived|endorsed --actor URI [--actor-name NAME]]\n\
         \x20                       seal and sign a head (creates the key file if absent)\n\
         \x20 verify <dir>          check a head against its attestations (exit 0 only if verified)\n\
         \x20 pubkey <key_path>     print the public key of a signing key (creates it if absent)\n\
         \x20 vectors <head_dir> --model MODEL_DIR [--data DATA_DIR] [--threads N]\n\
         \x20 tier-graph <graph.json> <out.json> [--exclude-nodegroup NG]... [--exclude-model ID]...\n\n\
         Memory (the emit stages rows in a DuckDB database and sorts them to Parquet;\n\
         DuckDB spills to disk under its memory limit):\n\
         \x20 --memory-limit SIZE   DuckDB memory limit, e.g. 512MB, 2GB (env {mem}).\n\
         \x20                       Default: 1/{div} of this machine's memory, at least {floor} MB,\n\
         \x20                       at most {cap} MB; 512MB where it cannot be read. Here: {limit}.\n\
         \x20                       Resident memory is higher: the limit does not cover Parquet\n\
         \x20                       write buffers or the emitter's own tables.\n\
         \x20 --threads N           DuckDB worker threads, at least 2 (env {thr}).\n\
         \x20                       Default: one per {per} MB of limit, up to the cores. Here: {threads}.\n\
         \x20                       Fewer threads need less memory; the head's bytes do not change.\n\
         \x20 --temp-dir DIR        Where the stage database and spill files go (env {tmp}).\n\
         \x20                       Default: <out_dir>/.rmstage. Set it when <out_dir> is on tmpfs\n\
         \x20                       (files there are held in RAM) or its disk is short of space:\n\
         \x20                       the stage can be several times the size of the input.\n\
         \x20 --max-temp-size SIZE  Cap on DuckDB's spill files (env {max}).\n\
         \x20                       Default: 90% of the free space in the temp dir.\n\
         \x20 --partition-by-nodegroup, --no-render-cache   make each sort smaller.\n\
         An emit that still runs out of memory exits non-zero, names the stage and these\n\
         flags, and leaves no manifest.json: the output directory is not a head.",
        mem = m::MEMORY_LIMIT_ENV,
        thr = m::THREADS_ENV,
        tmp = m::TEMP_DIR_ENV,
        max = m::MAX_TEMP_SIZE_ENV,
        div = m::MEMORY_LIMIT_DIVISOR,
        floor = m::MEMORY_LIMIT_FLOOR / 1_000_000,
        cap = m::MEMORY_LIMIT_CAP / 1_000_000,
        per = m::BYTES_PER_THREAD / 1_000_000,
        limit = s.memory_limit,
    )
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// `ros-madair-emit sign <dir> <key_path>` — seal a snapshot's manifest (rebuild
/// its content hashes / snapshot_id) and write a signed `attestations.json`
/// beside it. The build-time signing entry point; works on any emitted snapshot.
#[cfg(feature = "attest")]
fn sign_command(args: &[String]) -> ExitCode {
    let (Some(dir), Some(key)) = (args.get(2), args.get(3)) else {
        eprintln!(
            "usage: ros-madair-emit sign <dir> <key_path> \
             [--role derived|endorsed --actor <uri> [--actor-name <name>]]"
        );
        return ExitCode::from(2);
    };
    let mut actor: Option<String> = None;
    let mut actor_name = String::new();
    let mut role = ros_madair_emit::Role::Derived;
    let mut i = 4;
    while i < args.len() {
        match args[i].as_str() {
            "--actor" => {
                i += 1;
                actor = args.get(i).cloned();
            }
            "--actor-name" => {
                i += 1;
                actor_name = args.get(i).cloned().unwrap_or_default();
            }
            "--role" => {
                i += 1;
                role = match args.get(i).map(String::as_str) {
                    Some("derived") => ros_madair_emit::Role::Derived,
                    Some("endorsed") => ros_madair_emit::Role::Endorsed,
                    other => {
                        eprintln!("--role expects derived|endorsed, got {other:?}");
                        return ExitCode::from(2);
                    }
                };
            }
            other => {
                eprintln!("unknown flag {other:?}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let attribution = actor.as_deref().map(|a| (role, a, actor_name.as_str()));
    match ros_madair_emit::seal_and_sign(Path::new(dir), Path::new(key), attribution) {
        Ok(id) => {
            println!("{id}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sign failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "attest"))]
fn sign_command(_args: &[String]) -> ExitCode {
    eprintln!("`sign` needs the `attest` feature (it is on by default)");
    ExitCode::FAILURE
}

/// `ros-madair-emit verify <dir>` — recompute + verify a snapshot's attestations,
/// print `verified` / `unsigned` / `tampered: <reason>`. Exit 0 only when
/// verified, so a build/CI step can gate on it.
#[cfg(feature = "attest")]
fn verify_command(args: &[String]) -> ExitCode {
    let Some(dir) = args.get(2) else {
        eprintln!("usage: ros-madair-emit verify <dir>");
        return ExitCode::from(2);
    };
    match ros_madair_emit::verify_head(Path::new(dir)) {
        Ok(ros_madair_emit::HeadTrust::Verified {
            authored,
            attributions,
        }) => {
            if attributions.is_empty() {
                println!("verified ({authored} attestation(s); anonymous)");
            } else {
                for a in &attributions {
                    println!(
                        "verified: {:?} by {} <{}>",
                        a.role, a.actor_name, a.actor_id
                    );
                }
            }
            ExitCode::SUCCESS
        }
        // `verify_head` judges a HEAD and never returns this; a slice is verified
        // with `ros_madair_format::verify::verify_slice`.
        Ok(ros_madair_emit::HeadTrust::Slice { .. }) => {
            println!("slice (an offline slice, not a head)");
            ExitCode::from(1)
        }
        Ok(ros_madair_emit::HeadTrust::Unsigned) => {
            println!("unsigned");
            ExitCode::from(1)
        }
        Ok(ros_madair_emit::HeadTrust::Failed { reason }) => {
            println!("tampered: {reason}");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("verify failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "attest"))]
fn verify_command(_args: &[String]) -> ExitCode {
    eprintln!("`verify` needs the `attest` feature (it is on by default)");
    ExitCode::FAILURE
}

/// `ros-madair-emit pubkey <key_path>` — print the identity's public key in
/// `sec:publicKeyMultibase` form (mints the key if absent).
#[cfg(feature = "attest")]
fn pubkey_command(args: &[String]) -> ExitCode {
    let Some(key) = args.get(2) else {
        eprintln!("usage: ros-madair-emit pubkey <key_path>");
        return ExitCode::from(2);
    };
    match ros_madair_emit::SigningIdentity::load_or_create(Path::new(key)) {
        Ok(id) => {
            println!("{}", id.public_key_multibase());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "attest"))]
fn pubkey_command(_args: &[String]) -> ExitCode {
    eprintln!("`pubkey` needs the `attest` feature (it is on by default)");
    ExitCode::FAILURE
}

/// `ros-madair-emit tier-graph <graph.json> <out.json> [--exclude-nodegroup NG]...
/// [--exclude-model GRAPHID]...` — write the model file a head tiered with the
/// same exclusions may carry (`ros_madair_emit::tier_graph`). When the tier
/// excludes the model nothing is written, an existing `<out.json>` is removed,
/// and `excluded` is printed; otherwise `written`. A graph that cannot be cut
/// cleanly is an error (exit 1) and nothing is written.
fn tier_graph_command(args: &[String]) -> ExitCode {
    let mut positional: Vec<&String> = Vec::new();
    let mut tier = ros_madair_emit::TierFilter::default();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--exclude-nodegroup" | "--exclude-model" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("{} needs an id", args[i]);
                    return ExitCode::from(2);
                };
                if args[i] == "--exclude-nodegroup" {
                    tier.exclude_nodegroups.insert(v.clone());
                } else {
                    tier.exclude_models.insert(v.clone());
                }
                i += 1;
            }
            // Accepted so the emit's own tier flags can be passed through as they are.
            "--tier" => i += 1,
            _ => positional.push(&args[i]),
        }
        i += 1;
    }
    let [src, dst] = positional.as_slice() else {
        eprintln!(
            "usage: ros-madair-emit tier-graph <graph.json> <out.json> \
             [--exclude-nodegroup NG]... [--exclude-model GRAPHID]..."
        );
        return ExitCode::from(2);
    };
    let run = || -> Result<bool, ros_madair_emit::EmitError> {
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(src)?)?;
        match ros_madair_emit::tier_graph(&doc, &tier)? {
            Some(cut) => {
                std::fs::write(dst, serde_json::to_vec_pretty(&cut)?)?;
                Ok(true)
            }
            None => {
                if Path::new(dst.as_str()).exists() {
                    std::fs::remove_file(dst)?;
                }
                Ok(false)
            }
        }
    };
    match run() {
        Ok(written) => {
            println!("{}", if written { "written" } else { "excluded" });
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("tier-graph failed: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `ros-madair-emit vectors <head_dir> --model <model_dir> [--data <data_dir>]`
/// — add (or replace) `terms_vectors.parquet` in an already emitted head and
/// rebuild its manifest. `--data` is the emit input directory, for the schema
/// strings (model and field names); without it only the vocabulary is
/// embedded. The snapshot id changes, so sign the head again afterwards.
fn vectors_command(args: &[String]) -> ExitCode {
    let usage = "usage: ros-madair-emit vectors <head_dir> --model <model_dir> [--data <data_dir>] [--threads <n>]";
    let Some(head) = args.get(2) else {
        eprintln!("{usage}");
        return ExitCode::from(2);
    };
    let mut data: Option<String> = None;
    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--model" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    std::env::set_var(ros_madair_emit::vectors::MODEL_ENV, v);
                }
            }
            "--threads" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    std::env::set_var(ros_madair_emit::vectors::THREADS_ENV, v);
                }
            }
            "--data" => {
                i += 1;
                data = args.get(i).cloned();
            }
            other => {
                eprintln!("unknown flag {other:?}\n{usage}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let started = std::time::Instant::now();
    let embedder = match ros_madair_emit::vectors::embedder_from_env() {
        Ok(Some(e)) => e,
        Ok(None) => {
            eprintln!("no model given\n{usage}");
            return ExitCode::from(2);
        }
        Err(e) => {
            eprintln!("vectors: {e}");
            return ExitCode::FAILURE;
        }
    };
    let loaded = started.elapsed();
    match ros_madair_emit::vectors::add_term_vectors(
        Path::new(head),
        data.as_deref().map(Path::new),
        embedder.as_ref(),
    ) {
        Ok((Some(stats), stale)) => {
            println!(
                "{}: {} label + {} note vectors, model {} ({} d), {} bytes; model load {:.2}s, embedding {:.2}s, total {:.2}s",
                ros_madair_emit::TERM_VECTORS_FILE,
                stats.labels,
                stats.notes,
                stats.space.model,
                stats.space.dim,
                stats.bytes,
                loaded.as_secs_f64(),
                stats.embed_seconds,
                started.elapsed().as_secs_f64()
            );
            if stale {
                eprintln!("the snapshot id changed: attestations.json is now stale; run `ros-madair-emit sign` again");
            }
            ExitCode::SUCCESS
        }
        Ok((None, _)) => {
            println!("this head carries no string to embed; no file written");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("vectors: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    // Help first, for the emit and every subcommand: a `--help` taken as a
    // positional has been an output directory, and — as `pubkey --help` — a
    // freshly minted private key in a file named `--help`.
    if args.iter().skip(1).any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}\n\n{}", help_text());
        return ExitCode::SUCCESS;
    }
    match args.get(1).map(String::as_str) {
        Some("sign") => return sign_command(&args),
        Some("verify") => return verify_command(&args),
        Some("pubkey") => return pubkey_command(&args),
        Some("tier-graph") => return tier_graph_command(&args),
        Some("vectors") => return vectors_command(&args),
        _ => {}
    }

    let mut positional = Vec::new();
    let mut base_uri = "https://example.org/".to_string();
    // Tier (egress-by-emit scoped head, e.g. the insurer window). A head is tiered
    // only when `--tier <name>` is given; the exclusions physically drop rows at emit.
    let mut tier_name: Option<String> = None;
    let mut exclude_nodegroups: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut exclude_models: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut include_resources: Option<std::collections::HashSet<String>> = None;
    // Owner-declared provenance (presentation/policy, not crypto identity): the
    // display name/colour the trust UI shows beside the signature, the data's
    // owner-asserted currency, and the owner's freshness policy. All optional.
    let mut owner_name: Option<String> = None;
    let mut owner_colour: Option<String> = None;
    let mut as_of: Option<String> = None;
    let mut freshness_window_secs: Option<u64> = None;
    // Split-layers pairing (open/closed). `--layer-role` turns it on; the
    // `--closed-*` flags populate the closed policy (ignored for an open layer).
    let mut layer_role: Option<String> = None;
    let mut layer_owner: Option<String> = None;
    let mut layer_model: Option<String> = None;
    let mut closed_existence: Option<String> = None;
    let mut closed_distribution: Option<String> = None;
    let mut closed_window_secs: Option<u64> = None;
    let mut closed_grants: Vec<String> = Vec::new();
    let mut closed_approver: Option<String> = None;
    let mut closed_reasons: Vec<String> = Vec::new();
    let mut closed_friction_reason = false;
    let mut closed_friction_hold = false;
    // How this head composes when stacked (`manifest.compose`); edit = undeclared.
    let mut compose = ros_madair_format::ComposeMode::Edit;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--base-uri" => {
                i += 1;
                base_uri = args.get(i).cloned().unwrap_or(base_uri);
            }
            // Tier flags — build a default-deny scoped head (see `TierFilter`).
            "--tier" => {
                i += 1;
                tier_name = args.get(i).cloned();
            }
            "--exclude-nodegroup" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    exclude_nodegroups.insert(v.clone());
                }
            }
            "--exclude-model" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    exclude_models.insert(v.clone());
                }
            }
            "--include-resources" => {
                i += 1;
                match args.get(i).map(|f| (f.clone(), std::fs::read_to_string(f))) {
                    Some((_, Ok(s))) => {
                        include_resources = Some(
                            s.lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .map(String::from)
                                .collect(),
                        );
                    }
                    Some((f, Err(e))) => {
                        eprintln!("--include-resources: cannot read {f}: {e}");
                        return ExitCode::FAILURE;
                    }
                    None => {
                        eprintln!("--include-resources needs a file path");
                        return ExitCode::FAILURE;
                    }
                }
            }
            // Scale levers for a large server-side emit. They set the env vars
            // ros-madair-emit's `parquet` module reads, so the clustering config
            // need not be threaded through the CLI's empty config map:
            //  - partition each model's tiles per nodegroup, so each COPY sort is
            //    one nodegroup (~hundreds of k rows) not the whole model (millions);
            //  - drop the render-summary __cache (sheds ~49% of tile `data`);
            //  - raise the DuckDB memory cap above the 512MB on-device default.
            "--partition-by-nodegroup" => {
                std::env::set_var("ROS_MADAIR_EMIT_PARTITION_BY_NODEGROUP", "1")
            }
            // Provenance flags — owner-declared, domain-agnostic. Caller-provided
            // (not wall-clock) so the manifest/snapshot_id stays reproducible.
            "--owner-name" => {
                i += 1;
                owner_name = args.get(i).cloned();
            }
            "--owner-colour" | "--owner-color" => {
                i += 1;
                owner_colour = args.get(i).cloned();
            }
            "--as-of" => {
                i += 1;
                as_of = args.get(i).cloned();
            }
            "--freshness-window-secs" => {
                i += 1;
                match args.get(i).map(|v| v.parse::<u64>()) {
                    Some(Ok(n)) => freshness_window_secs = Some(n),
                    Some(Err(_)) => {
                        eprintln!("--freshness-window-secs needs an integer (seconds)");
                        return ExitCode::FAILURE;
                    }
                    None => {
                        eprintln!("--freshness-window-secs needs a value");
                        return ExitCode::FAILURE;
                    }
                }
            }
            // Split-layers flags (spike). --layer-role {open|closed} declares this
            // head is one half of an owner's pair; --closed-* populate the policy a
            // reader enforces + the UI renders its strings from.
            "--layer-role" => {
                i += 1;
                layer_role = args.get(i).cloned();
            }
            "--layer-owner" => {
                i += 1;
                layer_owner = args.get(i).cloned();
            }
            "--layer-model" => {
                i += 1;
                layer_model = args.get(i).cloned();
            }
            "--closed-existence" => {
                i += 1;
                closed_existence = args.get(i).cloned();
            }
            "--closed-distribution" => {
                i += 1;
                closed_distribution = args.get(i).cloned();
            }
            "--closed-window-secs" => {
                i += 1;
                match args.get(i).map(|v| v.parse::<u64>()) {
                    Some(Ok(n)) => closed_window_secs = Some(n),
                    _ => {
                        eprintln!("--closed-window-secs needs an integer (seconds)");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--closed-grant" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    closed_grants.push(v.clone());
                }
            }
            "--closed-approver" => {
                i += 1;
                closed_approver = args.get(i).cloned();
            }
            "--closed-reason" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    closed_reasons.push(v.clone());
                }
            }
            "--closed-friction-reason" => closed_friction_reason = true,
            "--closed-friction-hold" => closed_friction_hold = true,
            "--no-render-cache" => std::env::set_var("ROS_MADAIR_EMIT_RENDER_CACHE", "0"),
            // The per-model stores (tiles, edges, entry table, grid, …) are written
            // with DuckDB's default codec (snappy); this writes them as zstd, which
            // about halves a head that carries the render cache. Same schema, same
            // row groups; different bytes, so a different snapshot id.
            "--zstd" => std::env::set_var("ROS_MADAIR_EMIT_COMPRESSION", "zstd"),
            // `concept_labels.parquet` (collection membership, every label in every
            // language, scope notes) is written beside the concept catalogue by
            // default; this omits it, giving the head an emitter without the file
            // would have written.
            "--no-concept-labels" => std::env::set_var("ROS_MADAIR_EMIT_CONCEPT_LABELS", "0"),
            // The opt-in term vectors (`terms_vectors.parquet`): one embedding per
            // string the head carries, from the model in this directory
            // (`model.onnx`, `tokenizer.json`, `rm-embed.json`). Needs a build
            // with the `vectors` feature; without it the emit refuses rather
            // than silently writing no vectors.
            "--vectors-model" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--vectors-model needs a model directory");
                    return ExitCode::FAILURE;
                };
                std::env::set_var(ros_madair_emit::vectors::MODEL_ENV, v);
            }
            "--vectors-threads" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    std::env::set_var(ros_madair_emit::vectors::THREADS_ENV, v);
                }
            }
            // The opt-in native full-text index (`text_<graphid>.parquet`), via env
            // like the scale levers above (see `TextIndexConfig::from_env`):
            //  --text-index        index the resource descriptors (name, description);
            //  --text-fields a,b   …and these string nodes, by alias (implies the index);
            //  --text-all-strings  …and every string node (implies the index).
            "--text-index" => std::env::set_var("ROS_MADAIR_EMIT_TEXT_INDEX", "1"),
            "--text-fields" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--text-fields needs a comma-separated list of node aliases");
                    return ExitCode::FAILURE;
                };
                let prior = std::env::var("ROS_MADAIR_EMIT_TEXT_FIELDS").unwrap_or_default();
                std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", format!("{prior},{v}"));
            }
            "--text-all-strings" => {
                let prior = std::env::var("ROS_MADAIR_EMIT_TEXT_FIELDS").unwrap_or_default();
                std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", format!("{prior},*"));
            }
            "--compose" => {
                i += 1;
                compose = match args.get(i).map(String::as_str) {
                    Some("edit") => ros_madair_format::ComposeMode::Edit,
                    Some("contribute") => ros_madair_format::ComposeMode::Contribute,
                    other => {
                        eprintln!("--compose expects edit|contribute, got {other:?}");
                        return ExitCode::FAILURE;
                    }
                };
            }
            // The stage's memory settings (see `ros_madair_emit::memory`), via env
            // like the scale levers above.
            "--memory-limit" | "--threads" | "--temp-dir" | "--max-temp-size" => {
                let flag = args[i].as_str();
                let env = match flag {
                    "--memory-limit" => ros_madair_emit::memory::MEMORY_LIMIT_ENV,
                    "--threads" => ros_madair_emit::memory::THREADS_ENV,
                    "--temp-dir" => ros_madair_emit::memory::TEMP_DIR_ENV,
                    _ => ros_madair_emit::memory::MAX_TEMP_SIZE_ENV,
                };
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("{flag} needs a value");
                    return ExitCode::FAILURE;
                };
                if flag == "--threads" && v.parse::<usize>().is_err() {
                    eprintln!("--threads needs a whole number, got {v:?}");
                    return ExitCode::FAILURE;
                }
                std::env::set_var(env, v);
            }
            // An unknown flag is an error, not a positional (it used to become the
            // output directory).
            flag if flag.starts_with("--") => {
                eprintln!("unknown flag {flag:?}");
                return usage();
            }
            _ => positional.push(args[i].clone()),
        }
        i += 1;
    }
    if positional.len() != 2 {
        return usage();
    }
    // Tier exclusions without `--tier <name>` would silently do nothing (no manifest
    // declaration) — refuse loudly rather than emit a head that looks scoped but isn't.
    let tiered =
        !exclude_nodegroups.is_empty() || !exclude_models.is_empty() || include_resources.is_some();
    if tiered && tier_name.is_none() {
        eprintln!("tier exclusions (--exclude-nodegroup/--exclude-model/--include-resources) require --tier <name>");
        return ExitCode::FAILURE;
    }
    let tier = tier_name.map(|name| ros_madair_emit::TierFilter {
        name,
        exclude_nodegroups,
        exclude_models,
        include_resources,
    });
    // Build the provenance block only when the owner actually declared something —
    // all-None stays None, so an undeclared head's manifest is byte-identical to
    // before (no snapshot_id churn).
    let provenance = (owner_name.is_some()
        || owner_colour.is_some()
        || as_of.is_some()
        || freshness_window_secs.is_some())
    .then_some(ros_madair_emit::ProvenanceManifest {
        owner_display_name: owner_name,
        as_of,
        owner_colour,
        freshness_window_secs,
    });

    // Build the split-layers pairing when --layer-role was given. An `open` layer
    // carries no closed policy; a `closed` layer requires existence + distribution,
    // and otherwise is request-only (empty grants). Parsed into the typed enums so a
    // misspelled value fails loudly here, not at read time.
    let layer = match layer_role.as_deref() {
        None => None,
        Some(role_str) => {
            let role = match role_str {
                "open" => ros_madair_format::LayerRole::Open,
                "closed" => ros_madair_format::LayerRole::Closed,
                other => {
                    eprintln!("--layer-role must be 'open' or 'closed', got {other:?}");
                    return ExitCode::FAILURE;
                }
            };
            let (Some(owner_id), Some(model)) = (layer_owner, layer_model) else {
                eprintln!("--layer-role requires --layer-owner and --layer-model");
                return ExitCode::FAILURE;
            };
            let closed = if matches!(role, ros_madair_format::LayerRole::Closed) {
                let existence = match closed_existence.as_deref() {
                    Some("schema") => ros_madair_format::ExistenceLevel::Schema,
                    Some("existence") => ros_madair_format::ExistenceLevel::Existence,
                    _ => {
                        eprintln!("a closed layer needs --closed-existence {{schema|existence}}");
                        return ExitCode::FAILURE;
                    }
                };
                let distribution = match closed_distribution.as_deref() {
                    Some("on_phone") => ros_madair_format::Distribution::OnPhone,
                    Some("needs_signal") => ros_madair_format::Distribution::NeedsSignal,
                    _ => {
                        eprintln!(
                            "a closed layer needs --closed-distribution {{on_phone|needs_signal}}"
                        );
                        return ExitCode::FAILURE;
                    }
                };
                let request =
                    closed_approver.map(|approver_label| ros_madair_format::RequestPolicy {
                        approver_label,
                        reasons: closed_reasons,
                        friction: None,
                    });
                Some(ros_madair_format::ClosedPolicy {
                    existence,
                    distribution,
                    window_secs: closed_window_secs.unwrap_or(1800),
                    grants: closed_grants,
                    request,
                    friction: (closed_friction_reason || closed_friction_hold).then_some({
                        ros_madair_format::Friction {
                            reason: closed_friction_reason,
                            hold: closed_friction_hold,
                        }
                    }),
                })
            } else {
                None
            };
            Some(ros_madair_format::LayerPairing {
                role,
                owner_id,
                model,
                closed,
            })
        }
    };

    // The CLM reference handler is registered so the CLI indexes `reference`
    // fields (core knows no `reference` — the handler does). Default per-graph
    // clustering (geo ⊕ descriptor); pass per-graph config programmatically.
    let registry = ros_madair_emit::default_registry();
    let config_by_graph: HashMap<String, ros_madair_emit::ClusterConfig> = HashMap::new();
    // Progress to STDERR (stdout stays clean for the summary JSON).
    let mut on_progress = |p: ros_madair_emit::EmitProgress| {
        match p {
            ros_madair_emit::EmitProgress::Phase(name) => eprintln!("PROGRESS phase {name}"),
            ros_madair_emit::EmitProgress::Streaming { done, total } => {
                let pct = if total > 0 { done * 100 / total } else { 0 };
                eprintln!("PROGRESS streaming {done}/{total} ({pct}%)");
            }
        }
        std::ops::ControlFlow::Continue(())
    };
    match ros_madair_emit::emit_parquet_composing(
        &positional[0],
        &positional[1],
        &base_uri,
        &registry,
        &config_by_graph,
        tier.as_ref(),
        provenance.as_ref(),
        layer.as_ref(),
        compose,
        &mut on_progress,
    ) {
        Ok(summaries) => {
            println!("{}", serde_json::to_string_pretty(&summaries).unwrap());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!(
                "emit failed: {e}\n{} holds no manifest.json and is not a usable head.",
                positional[1]
            );
            ExitCode::FAILURE
        }
    }
}

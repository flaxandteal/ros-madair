// SPDX-License-Identifier: AGPL-3.0-or-later
//! `ros-madair-mcp`: serve one stack of layers over MCP on stdio.

use ros_madair_mcp::{config, protocol, session::Session};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = match config::parse(&args, &|k| std::env::var(k).ok()) {
        Ok(c) => c,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let library = match config::branches(&args, &|k| std::env::var(k).ok()) {
        Ok(b) => b,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let mut loaded: Option<ros_madair_mcp::branch::Ontology> = None;
    if !library.ontology.is_empty() {
        // The ontology's own hierarchy: a class or property in a query also
        // reaches what the ontology places beneath it. `--expansion` adds to it.
        match ros_madair_mcp::branch::Ontology::load(&library.ontology) {
            Ok(ontology) => {
                let derived = ontology.expansion();
                eprintln!(
                    "ros-madair-mcp: ontology hierarchy: {} classes, {} properties, {} inverse pairs (a class or property in a query also matches those beneath it)",
                    derived.sub_classes.len(),
                    derived.sub_properties.len(),
                    derived.inverse_properties.len()
                );
                ros_madair_mcp::branch::extend_expansion(&mut config.expansion, derived);
                loaded = Some(ontology);
            }
            Err(message) => {
                eprintln!("ros-madair-mcp: cannot read the ontology: {message}");
                std::process::exit(1);
            }
        }
    }
    let vectors = match config::vectors(&args, &|k| std::env::var(k).ok()) {
        Ok(v) => v,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    #[allow(unused_mut)]
    let mut session = match Session::open(&config) {
        Ok(s) => s,
        Err(message) => {
            // A layer the trust policy refuses, a missing directory, no graphs.
            eprintln!("ros-madair-mcp: cannot open: {message}");
            std::process::exit(1);
        }
    };
    if let Some(dir) = &vectors.model {
        // Asked for and impossible is an error, not a silent lexical server.
        #[cfg(not(feature = "vectors"))]
        {
            eprintln!(
                "ros-madair-mcp: --vectors-model {} was given, but this binary was built without the `vectors` feature (no embedding supplier). Rebuild with `--features vectors`.",
                dir.display()
            );
            std::process::exit(2);
        }
        #[cfg(feature = "vectors")]
        {
            let started = std::time::Instant::now();
            let embedder = match ros_madair_embed::OnnxEmbedder::open(dir, vectors.threads) {
                Ok(e) => e,
                Err(message) => {
                    eprintln!("ros-madair-mcp: cannot load the embedding model: {message}");
                    std::process::exit(1);
                }
            };
            let loaded = started.elapsed();
            match session.enable_vectors(Box::new(embedder)) {
                Ok(_) => eprintln!(
                    "ros-madair-mcp: semantic channel: {} (model load {} ms, vectors {} ms)",
                    session.semantic.status_json(),
                    loaded.as_millis(),
                    (started.elapsed() - loaded).as_millis()
                ),
                Err(message) => {
                    eprintln!("ros-madair-mcp: cannot read the term vectors: {message}");
                    std::process::exit(1);
                }
            }
        }
    }
    let memory = match config::memory(&args, &|k| std::env::var(k).ok()) {
        Ok(m) => m,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if let Some(ontology) = loaded {
        // Before the memory (and the library): the journal's grafts and
        // extensions are replayed against it. With a memory directory and no
        // library the server has `extend` and not `graft`.
        match session.attach_ontology(ontology) {
            Ok(checked) => {
                if library.dir.is_none() {
                    eprintln!(
                        "ros-madair-mcp: ontology: {} classes, {} properties, {} (no branch library: `extend` is offered with a memory directory, `graft` is not)",
                        checked.ontology.classes(),
                        checked.ontology.property_count(),
                        checked.ontology.literal_said()
                    );
                    // The base's own models against the ontology: everything, for the operator.
                    for line in checked.base.report() {
                        eprintln!("ros-madair-mcp: ontology: {line}");
                    }
                }
            }
            Err(message) => {
                eprintln!("ros-madair-mcp: cannot attach the ontology: {message}");
                std::process::exit(1);
            }
        }
    }
    if let Some(dir) = &library.dir {
        // Before the memory: its journal's grafts are replayed against the library.
        match session.attach_branches(dir, &library.ontology) {
            Ok(lib) => {
                eprintln!(
                    "ros-madair-mcp: branches: {} ({} offered, {} not; ontology: {} classes, {} properties, {})",
                    dir.display(),
                    lib.branches.len(),
                    lib.rejected.len(),
                    lib.ontology.classes(),
                    lib.ontology.property_count(),
                    lib.ontology.literal_said()
                );
                // The base's own models against the ontology: everything, for the operator.
                for line in lib.base.report() {
                    eprintln!("ros-madair-mcp: ontology: {line}");
                }
                for r in &lib.rejected {
                    eprintln!(
                        "ros-madair-mcp: branches: {} is NOT offered: {}",
                        r.file, r.why
                    );
                }
            }
            Err(message) => {
                eprintln!("ros-madair-mcp: cannot attach the branch library: {message}");
                std::process::exit(1);
            }
        }
    }
    if let Some(dir) = &memory.dir {
        // Asked for and impossible is an error, not a silently read-only server.
        if let Err(message) =
            session.attach_memory_named(dir, memory.key.as_deref(), memory.name.as_deref())
        {
            eprintln!("ros-madair-mcp: cannot attach the memory directory: {message}");
            std::process::exit(1);
        }
        if let Some(on) = memory.fields {
            session.memory_fields = on;
        }
        session.memory_text_cap = memory.text_cap;
        if let Some(n) = memory.name_cap {
            session.memory_name_cap = n;
        }
        let mem = session.memory.as_ref().unwrap();
        eprintln!(
            "ros-madair-mcp: memory: {} ({} remembered fact(s); {}; field list in overview: {}; text cap: {})",
            dir.display(),
            mem.facts().len(),
            if mem.signed() { "signed" } else { "UNSIGNED: no --memory-key" },
            if session.memory_fields { "on" } else { "off" },
            match session.memory_text_cap {
                Some(n) => format!("EXPERIMENTAL, {n} characters (names {})", session.memory_name_cap),
                None => "none".to_string(),
            }
        );
    }
    let cut = match config::cut(&args) {
        Ok(c) => c,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if let Some(out) = &cut.out {
        // Not a server run: cut the memory layer for a tier, say what was
        // left out, and stop.
        let tier = ros_madair_emit::TierFilter {
            name: cut.tier_name.clone().unwrap_or_default(),
            exclude_models: cut.exclude_models.iter().cloned().collect(),
            exclude_nodegroups: cut.exclude_nodegroups.iter().cloned().collect(),
            include_resources: None,
        };
        match session.cut_memory(&tier, &cut.below, out, cut.key.as_deref()) {
            Ok(report) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string())
                );
                return;
            }
            Err(message) => {
                eprintln!("ros-madair-mcp: cannot cut the memory layer: {message}");
                std::process::exit(1);
            }
        }
    }
    for gap in session.reader.tier_gaps() {
        eprintln!("ros-madair-mcp: WARNING: {gap}");
    }
    eprintln!(
        "ros-madair-mcp: {} layer(s), {} model(s); serving on stdio",
        config.layers.len(),
        session.models.len()
    );
    session
        .wire
        .full
        .set(config::full_source(&args, &|k| std::env::var(k).ok()));
    session.hint_mode = match config::base_form_hint(&args, &|k| std::env::var(k).ok()) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    {
        let started = std::time::Instant::now();
        let profile = session.lang_profile();
        eprintln!(
            "ros-madair-mcp: languages: {} ({} string field(s) sampled, {} not; {} ms); base-form hint: {}",
            profile.to_json(),
            profile.fields_sampled,
            profile.fields_skipped,
            started.elapsed().as_millis(),
            match session.base_form_hint() {
                Some(l) if l.is_empty() => "on (forced)".to_string(),
                Some(l) => format!("on ({})", l.join(", ")),
                None => "off".to_string(),
            }
        );
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    if let Err(e) = protocol::serve(&mut session, stdin.lock(), stdout.lock()) {
        eprintln!("ros-madair-mcp: {e}");
        std::process::exit(1);
    }
}

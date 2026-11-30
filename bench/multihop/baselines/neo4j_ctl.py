#!/usr/bin/env python3
"""Neo4j Community (Docker) for the multihop baseline.

  python -I neo4j_ctl.py import CSV_DIR WORK_DIR   # neo4j-admin database import full
  python -I neo4j_ctl.py start  WORK_DIR           # server on 127.0.0.1:7687, auth off
  python -I neo4j_ctl.py index  WORK_DIR           # id range index per label + Building(role)
  python -I neo4j_ctl.py stop

Labels = models, relationship types = predicates, per-model ID spaces, `id` stored as a
string property. neo4j-admin import needs header rows in its own syntax, so the SPEC CSVs
are re-written header-less and gzipped into WORK_DIR/import (neo4j-admin reads .gz) next
to small header files; the SPEC files are not modified.
Settings are in CONFIG below and are copied into the results JSON by run.py.
"""
import glob, gzip, json, os, shutil, subprocess, sys, time

IMAGE = "neo4j:2026.10.2-community"
CONTAINER = "rm-bench-neo4j"
CONFIG = {
    "image": IMAGE,
    "heap": "4G",              # initial = max
    "pagecache": "store size x 1.2, capped at 4G (min 128M); computed at start, recorded per run",
    "container_memory_limit": "10g",
    "import_heap": "2G",
    "import_max_off_heap": "2G",
    "auth": "none",
    "bolt": "127.0.0.1:7687",
    "indexes": ["RANGE INDEX on :<Model>(id) for every model", "RANGE INDEX on :Building(role)",
                "POINT INDEX on :Building(location) (location = point({longitude: lng, latitude: lat}), WGS-84)",
                "RANGE INDEX on :Building(role, lng) (composite)"],
}


def docker(*args, check=True, **kw):
    return subprocess.run(["docker", *args], check=check, **kw)


def user():
    return f"{os.getuid()}:{os.getgid()}"


def prep_import(csv_dir, imp):
    os.makedirs(imp, exist_ok=True)
    nodes, rels = [], []
    for p in sorted(glob.glob(os.path.join(csv_dir, "nodes_*.csv"))):
        m = os.path.basename(p)[len("nodes_"):-4]
        hdr = f"id:ID({m}),name" + (",role,lng:double,lat:double" if m == "Building" else "")
        nodes.append((m, hdr, p))
    for p in sorted(glob.glob(os.path.join(csv_dir, "edges__*__*__*.csv"))):
        s, pred, t = os.path.basename(p)[len("edges__"):-4].split("__")
        rels.append((pred, f":START_ID({s}),:END_ID({t})", p))
    args = []
    for kind, items in (("nodes", nodes), ("relationships", rels)):
        for name, hdr, src in items:
            base = os.path.basename(src)[:-4]
            with open(os.path.join(imp, f"{base}.header.csv"), "w") as f:
                f.write(hdr + "\n")
            gz = os.path.join(imp, f"{base}.csv.gz")
            if not os.path.exists(gz) or os.path.getmtime(gz) < os.path.getmtime(src):
                with open(src, "rb") as fi, gzip.open(gz + ".tmp", "wb", compresslevel=1) as fo:
                    fi.readline()  # drop the SPEC header row
                    shutil.copyfileobj(fi, fo, 1 << 20)
                os.replace(gz + ".tmp", gz)
            args.append(f"--{kind}={name}=/import/{base}.header.csv,/import/{base}.csv.gz")
    return args


def cmd_import(csv_dir, work):
    work = os.path.abspath(work)
    imp, data, logs = (os.path.join(work, d) for d in ("import", "data", "logs"))
    if os.path.exists(data) and os.listdir(data):
        sys.exit(f"{data} not empty; remove it to re-import")
    os.makedirs(data, exist_ok=True); os.makedirs(logs, exist_ok=True)
    args = prep_import(csv_dir, imp)
    t0 = time.time()
    docker("run", "--rm", "--name", CONTAINER + "-import", "--user", user(),
           "--memory", CONFIG["container_memory_limit"],
           "-e", f"HEAP_SIZE={CONFIG['import_heap']}",
           "-v", f"{data}:/data", "-v", f"{imp}:/import:ro", "-v", f"{logs}:/logs",
           IMAGE, "neo4j-admin", "database", "import", "full", "neo4j",
           "--overwrite-destination=true", f"--max-off-heap-memory={CONFIG['import_max_off_heap']}",
           "--threads=2", *args)
    print(f"import {time.time() - t0:.1f}s")


PAGECACHE_CAP = 4 << 30
PAGECACHE_MIN = 128 << 20


def store_bytes(work):
    # store + index files only: data/transactions holds preallocated tx logs (~256 MiB each)
    n = 0
    for root, _, files in os.walk(os.path.join(work, "data", "databases")):
        for f in files:
            try:
                n += os.path.getsize(os.path.join(root, f))
            except OSError:
                pass
    return n


def pagecache_for(work):
    b = int(store_bytes(work) * 1.2)
    return f"{max(PAGECACHE_MIN, min(PAGECACHE_CAP, b)) >> 20}m"


def to_mib(v):
    import re
    m = re.match(r"^\s*([\d.]+)\s*([kmgt]?)i?b?\s*$", v.lower())
    x, u = float(m.group(1)), m.group(2)
    return round(x * {"": 1 / (1 << 20), "k": 1 / 1024, "m": 1, "g": 1024, "t": 1 << 20}[u])


def cmd_start(work):
    work = os.path.abspath(work)
    pc = pagecache_for(work)
    print(f"store {store_bytes(work) >> 20} MiB -> pagecache {pc}")
    docker("rm", "-f", CONTAINER, check=False, capture_output=True)
    docker("run", "-d", "--name", CONTAINER, "--user", user(),
           "--memory", CONFIG["container_memory_limit"],
           "-p", "127.0.0.1:7687:7687",
           "-e", "NEO4J_AUTH=none",
           "-e", f"NEO4J_server_memory_heap_initial__size={CONFIG['heap']}",
           "-e", f"NEO4J_server_memory_heap_max__size={CONFIG['heap']}",
           "-e", f"NEO4J_server_memory_pagecache_size={pc}",
           "-e", "NEO4J_server_http_enabled=false",
           "-v", f"{work}/data:/data", "-v", f"{work}/logs:/logs",
           IMAGE)
    from neo4j import GraphDatabase
    for _ in range(120):
        try:
            with GraphDatabase.driver("bolt://127.0.0.1:7687", auth=None) as d:
                d.verify_connectivity()
                print("neo4j up")
                return
        except Exception:
            time.sleep(1)
    sys.exit("neo4j did not come up; see " + f"{work}/logs")


def cmd_index(work):
    from neo4j import GraphDatabase
    with GraphDatabase.driver("bolt://127.0.0.1:7687", auth=None) as d, d.session() as s:
        labels = [r["label"] for r in s.run("CALL db.labels() YIELD label RETURN label")]
        for l in labels:
            s.run(f"CREATE INDEX idx_{l}_id IF NOT EXISTS FOR (n:{l}) ON (n.id)").consume()
        s.run("CREATE INDEX idx_Building_role IF NOT EXISTS FOR (n:Building) ON (n.role)").consume()
        # C1: give Neo4j a proper spatial path (point property + POINT INDEX) and a composite
        # range alternative; the planner picks. Auto-commit batched write.
        s.run("MATCH (b:Building) WHERE b.location IS NULL AND b.lng IS NOT NULL "
              "CALL (b) { SET b.location = point({longitude: b.lng, latitude: b.lat}) } "
              "IN TRANSACTIONS OF 50000 ROWS").consume()
        s.run("CREATE POINT INDEX idx_Building_location IF NOT EXISTS FOR (n:Building) ON (n.location)").consume()
        s.run("CREATE INDEX idx_Building_role_lng IF NOT EXISTS FOR (n:Building) ON (n.role, n.lng)").consume()
        s.run("CALL db.awaitIndexes(3600)").consume()
        idx = [dict(r) for r in s.run("SHOW INDEXES YIELD name, type, labelsOrTypes, properties, state")]
        print(json.dumps(idx, indent=1))
        counts = {l: s.run(f"MATCH (n:{l}) RETURN count(n) AS c").single()["c"] for l in labels}
        rels = s.run("MATCH ()-[r]->() RETURN type(r) AS t, count(*) AS c ORDER BY t").data()
        print(json.dumps({"nodes": counts, "rels": {r["t"]: r["c"] for r in rels}}, indent=1))
        eff = s.run("SHOW SETTINGS YIELD name, value WHERE name = 'server.memory.pagecache.size' "
                    "RETURN value").single()["value"]
    want = pagecache_for(os.path.abspath(work))
    print(f"pagecache effective {eff}, store now needs {want}")
    if to_mib(eff) != to_mib(want):
        print("restarting so the page cache matches the indexed store")
        cmd_start(work)


def cmd_stop():
    docker("stop", CONTAINER, check=False)
    docker("rm", CONTAINER, check=False, capture_output=True)


if __name__ == "__main__":
    c = sys.argv[1]
    {"import": lambda: cmd_import(sys.argv[2], sys.argv[3]),
     "start": lambda: cmd_start(sys.argv[2]),
     "index": lambda: cmd_index(sys.argv[2]),
     "stop": cmd_stop}[c]()

#!/usr/bin/env python3
"""Load the SPEC CSV export into a DuckDB file with node/edge tables + a DuckPGQ property graph.

  python -I load_duckdb.py CSV_DIR DB_FILE

Tables: n_<Model>(id VARCHAR PRIMARY KEY, name, [role, lng, lat]) and
e_<pred>(src VARCHAR, tgt VARCHAR) (predicate names are unique across the schema; the
loader refuses if not). ART indexes on e_<pred>(src) and e_<pred>(tgt).
Property graph `hop`: vertex label = model, edge label = e_<predicate> (DuckPGQ labels are
case-insensitive and must be unique, and predicate `example` collides with model `Example`).
The property graph persists in DB_FILE (duckpgq 61f5d082 on DuckDB 1.5.6); the DDL is also
written to DB_FILE + '.pgq.sql' for the record.
Needs DuckDB 1.5.6: on 2.0.0/2.0.1 duckpgq loads but its parser hook never fires
(CREATE PROPERTY GRAPH -> "syntax error at or near PROPERTY").
"""
import glob, os, re, sys, time

import duckdb

IDENT = re.compile(r"^[A-Za-z][A-Za-z0-9_]*$")


def scan(csv_dir):
    models = []
    for p in sorted(glob.glob(os.path.join(csv_dir, "nodes_*.csv"))):
        m = os.path.basename(p)[len("nodes_"):-4]
        assert IDENT.match(m), m
        models.append((m, p))
    edges = []
    for p in sorted(glob.glob(os.path.join(csv_dir, "edges__*__*__*.csv"))):
        s, pred, t = os.path.basename(p)[len("edges__"):-4].split("__")
        assert all(IDENT.match(x) for x in (s, pred, t)), p
        edges.append((s, pred, t, p))
    preds = [e[1] for e in edges]
    assert len(preds) == len(set(preds)), f"predicate names not unique: {preds}"
    return models, edges


def pgq_ddl(models, edges):
    v = ",\n  ".join(f"n_{m} LABEL {m}" for m, _ in models)
    e = ",\n  ".join(
        f"e_{p} SOURCE KEY (src) REFERENCES n_{s} (id) DESTINATION KEY (tgt) REFERENCES n_{t} (id) LABEL e_{p}"
        for s, p, t, _ in edges)
    return f"CREATE PROPERTY GRAPH hop\nVERTEX TABLES (\n  {v}\n)\nEDGE TABLES (\n  {e}\n);"


def main():
    csv_dir, db = sys.argv[1], sys.argv[2]
    models, edges = scan(csv_dir)
    if os.path.exists(db):
        sys.exit(f"{db} exists; remove it first")
    con = duckdb.connect(db)
    con.execute("INSTALL duckpgq FROM community; LOAD duckpgq;")
    t0 = time.time()
    for m, p in models:
        cols = "id VARCHAR PRIMARY KEY, name VARCHAR"
        if m == "Building":
            cols += ", role VARCHAR, lng DOUBLE, lat DOUBLE"
        con.execute(f"CREATE TABLE n_{m} ({cols})")
        con.execute(f"INSERT INTO n_{m} SELECT * FROM read_csv(?, header=true, all_varchar=false)", [p])
    for s, pred, t, p in edges:
        con.execute(f"CREATE TABLE e_{pred} AS SELECT src::VARCHAR AS src, tgt::VARCHAR AS tgt "
                    f"FROM read_csv(?, header=true, columns={{'src':'VARCHAR','tgt':'VARCHAR'}})", [p])
        con.execute(f"CREATE INDEX e_{pred}_src ON e_{pred}(src)")
        con.execute(f"CREATE INDEX e_{pred}_tgt ON e_{pred}(tgt)")
    con.execute("CREATE INDEX n_Building_role ON n_Building(role)")
    ddl = pgq_ddl(models, edges)
    con.execute(ddl)
    with open(db + ".pgq.sql", "w") as f:
        f.write(ddl + "\n")
    con.execute("CHECKPOINT")
    for m, _ in models:
        print(m, con.execute(f"SELECT count(*) FROM n_{m}").fetchone()[0])
    for _, pred, _, _ in edges:
        print(pred, con.execute(f"SELECT count(*) FROM e_{pred}").fetchone()[0])
    print(f"load {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main()

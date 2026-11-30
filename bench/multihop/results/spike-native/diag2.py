import duckdb, json, re, statistics, sys, time
H=sys.argv[1]
c=duckdb.connect()
c.execute(f"CREATE VIEW edges_p AS SELECT * FROM read_parquet('{H}/head/edges_*.parquet')")
preds=c.execute("SELECT DISTINCT src_node, src_nodegroup FROM edges_p ORDER BY 1,2").fetchall()
parts=[];name={}
for i,(n,g) in enumerate(preds):
    c.execute(f"CREATE TABLE e{i} AS SELECT src_resource, src_tile, target_resource FROM edges_p WHERE src_node='{n}' AND src_nodegroup='{g}' ORDER BY src_resource, target_resource")
    c.execute(f"CREATE INDEX e{i}s ON e{i}(src_resource); CREATE INDEX e{i}t ON e{i}(target_resource)")
    parts.append(f"SELECT src_resource, '{n}' AS src_node, '{g}' AS src_nodegroup, src_tile, target_resource FROM e{i}"); name[n]=f"e{i}"
c.execute("CREATE VIEW edges AS "+" UNION ALL ".join(parts))
fr=json.load(open(f"{H}/frontier.json"))
seeds={b["bucket"]:b["seeds"] for b in fr["F1"]["buckets"]}
MO,LA,KH="02b00002-0000-4000-8000-000000000000","02b00004-0000-4000-8000-000000000000","01b00003-0000-4000-8000-000000000000"
def compiled(s): return f"SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '{KH}' AND src_nodegroup = '01c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '{LA}' AND src_nodegroup = '02c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT src_resource AS resource_id FROM edges WHERE src_node = '{MO}' AND target_resource = '{s}'))"
def direct(s): return f"SELECT DISTINCT target_resource AS resource_id FROM {name[KH]} WHERE src_resource IN (SELECT DISTINCT target_resource FROM {name[LA]} WHERE src_resource IN (SELECT DISTINCT src_resource FROM {name[MO]} WHERE target_resource = '{s}'))"
def nodistinct(s): return f"SELECT DISTINCT target_resource AS resource_id FROM {name[KH]} WHERE src_resource IN (SELECT target_resource FROM {name[LA]} WHERE src_resource IN (SELECT src_resource FROM {name[MO]} WHERE target_resource = '{s}'))"
def joins(s): return f"SELECT DISTINCT k.target_resource FROM {name[MO]} m JOIN {name[LA]} l ON l.src_resource=m.src_resource JOIN {name[KH]} k ON k.src_resource=l.target_resource WHERE m.target_resource='{s}'"
def t(f,ss):
    for s in ss: c.execute(f(s)).fetchall()
    ms=[]
    for s in ss:
        per=[]
        for i in range(5):
            t0=time.perf_counter(); c.execute(f(s)).fetchall(); per.append((time.perf_counter()-t0)*1e3)
        ms.append(statistics.median(per))
    return statistics.median(ms)
for setup in ("", "SET dynamic_or_filter_threshold=100000", "SET index_scan_max_count=1000000; SET index_scan_percentage=0.05"):
    if setup: c.execute(setup)
    print("--", setup or "defaults", c.execute("select current_setting('dynamic_or_filter_threshold'), current_setting('index_scan_max_count'), current_setting('index_scan_percentage')").fetchone())
    for th in (1,4):
        c.execute(f"SET threads={th}")
        for b in ("1","10","100","1000","10000"):
            print(f"threads={th} F1@{b:5}", "  ".join(f"{n}={t(f,seeds[b]):7.2f}" for n,f in (("compiled",compiled),("joins",joins))), flush=True)

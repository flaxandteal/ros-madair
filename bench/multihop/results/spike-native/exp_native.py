import duckdb, json, re, statistics, sys, time
H=sys.argv[1]; LOW="/home/philtweir/Cód/Oscailte/magic/RosMadair-sandbox-parquet/bench/multihop/queries/lowered"
seeds=json.load(open(f"{H}/seeds.json"))
def sql_for(q):
    t="\n".join(l for l in open(f"{LOW}/{q}.sql") if not l.startswith("--"))
    m=re.search(r'seed Some\("([^"]+)"', open(f"{LOW}/{q}.sql").read()); return t, m.group(1)
SPL="SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF'"
def fill(q,t,orig,s):
    return t.replace(SPL,f"SELECT '{s}' AS resource_id").replace(orig,s)
def bench(c,label,qs=("Q3","Q4","Q6","Q7")):
    out=[]
    for th in (0,1):
        if th: c.execute("SET threads=1")
        else: c.execute("RESET threads")
        row=[]
        for q in qs:
            t,orig=sql_for(q); ss=seeds[q]
            for s in ss: c.execute(fill(q,t,orig,s)).fetchall()
            ms=[]
            for s in ss:
                x=fill(q,t,orig,s); per=[]
                for i in range(5):
                    t0=time.perf_counter(); r=c.execute(x).fetchall(); per.append((time.perf_counter()-t0)*1e3)
                ms.append(statistics.median(per))
            row.append(statistics.median(ms))
        out.append(row)
    print(f"{label:34}"+"  ".join(f"{a:6.1f}/{b:6.1f}" for a,b in zip(*out)), flush=True)
def base(c):
    c.execute(f"CREATE TABLE concept_index AS SELECT * FROM read_parquet('{H}/head/concepts_0*.parquet')")
    for v,p in (("edges","edges_*"),("edges_rev","redges_*"),("tiles","tiles_*")):
        c.execute(f"CREATE VIEW {v}_p AS SELECT * FROM read_parquet('{H}/head/{p}.parquet')")
print(f"{'variant (default threads / 1 thread)':34}"+"  ".join(f"{q:>13}" for q in ("Q3","Q4","Q6","Q7")))
# V0
c=duckdb.connect(); base(c)
for v in ("edges","edges_rev","tiles"): c.execute(f"CREATE VIEW {v} AS SELECT * FROM {v}_p")
bench(c,"V0 parquet views")
if len(sys.argv)<3:
    # V1 single native
    c=duckdb.connect(); base(c)
    for v in ("edges","edges_rev","tiles"): c.execute(f"CREATE TABLE {v} AS SELECT * FROM {v}_p")
    bench(c,"V1 single native tables")
    c.execute("CREATE INDEX a ON edges(src_resource); CREATE INDEX b ON edges(target_resource)")
    bench(c,"V1+ART")
# V2 per-predicate behind a UNION ALL view
def perpred(art, sort):
    c=duckdb.connect(); base(c); c.execute("CREATE TABLE tiles AS SELECT * FROM tiles_p")
    c.execute("CREATE TABLE edges_rev AS SELECT * FROM edges_rev_p")
    t0=time.perf_counter()
    preds=c.execute("SELECT DISTINCT src_node, src_nodegroup FROM edges_p").fetchall()
    parts=[]
    for i,(n,g) in enumerate(preds):
        c.execute(f"CREATE TABLE e{i} AS SELECT src_resource, src_tile, target_resource FROM edges_p WHERE src_node='{n}' AND src_nodegroup='{g}' ORDER BY {sort}")
        if art: c.execute(f"CREATE INDEX e{i}s ON e{i}(src_resource); CREATE INDEX e{i}t ON e{i}(target_resource)")
        parts.append(f"SELECT src_resource, '{n}' AS src_node, '{g}' AS src_nodegroup, src_tile, target_resource FROM e{i}")
    c.execute("CREATE VIEW edges AS "+" UNION ALL ".join(parts))
    return c,(time.perf_counter()-t0)*1e3,len(preds)
for art in ((False,True) if len(sys.argv)<3 else (True,)):
    for sort in (("src_resource","target_resource") if len(sys.argv)<3 else ("src_resource",)):
        c,ms,n=perpred(art,sort)
        print('mem MiB', c.execute('SELECT sum(memory_usage_bytes)/1048576 FROM duckdb_memory()').fetchone()[0])
        bench(c,f"V2 per-pred({n}) sort={sort[:3]} art={int(art)} [{ms:.0f}ms]")

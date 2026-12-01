#!/usr/bin/env python3
import json,re,statistics as st,collections,sys
B="/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-rerun"
def sms(r):
    m=re.findall(r"(?:ok|refused) in (\d+) ms",r.get("stderr","") or ""); return int(m[-1]) if m else None
def pct(xs,p):
    xs=sorted(xs); return xs[min(len(xs)-1,int(round(p*(len(xs)-1))))]
def row(name,rows,nq):
    q=[r for r in rows if r["tool"]!="tools"]
    by=collections.Counter(r["tool"] for r in q)
    nc=sum(1 for r in q if (r.get("result") or "").startswith('{"needs_choice"')) 
    err=sum(1 for r in q if r.get("is_error"))
    b=sum(len(r.get("result") or "") for r in q)
    s=[x for x in map(sms,q) if x is not None]
    out={"run":name,"questions":nq,"calls":len(q),"calls_per_q":round(len(q)/nq,2),"by_tool":dict(by),"needs_choice":nc,"refused_or_error":err,
         "bytes":b,"bytes_per_q":round(b/nq),"approx_tokens_per_q":round(b/nq/4),"tools_list_bytes":max([len(r.get("result") or "") for r in rows if r["tool"]=="tools"] or [0]),
         "wall_ms_median":st.median(r["ms"] for r in q),"wall_ms_p90":pct([r["ms"] for r in q],.9),"wall_ms_max":max(r["ms"] for r in q)}
    if s: out.update(server_ms_median=st.median(s),server_ms_p90=pct(s,.9),server_ms_max=max(s))
    return out
old=[json.loads(l) for l in open("/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-test/calls.jsonl")]
res=[row("previous (2026-11-30, fable, format 7, b3b2ba5)",old,30)]
for run,nq in [("a-sonnet-vec",30),("b-sonnet-plain",30),("c-haiku-vec",30),("g-sonnet",24),("h-haiku",24),("i-sonnet2",24),("k-sonnet-cairn",8)]:
    res.append(row(run,[json.loads(l) for l in open(f"{B}/runs/{run}/calls.jsonl")],nq))
for r in res: print(json.dumps(r,ensure_ascii=False))
json.dump(res,open(B+"/transcripts/tables.json","w"),indent=1,ensure_ascii=False)

#!/usr/bin/env python3
import json,sys,re,statistics as st
def load(run):
    return [json.loads(l) for l in open(f"/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-rerun/runs/{run}/calls.jsonl")]
def server_ms(r):
    m=re.findall(r"(?:ok|refused) in (\d+) ms",r.get("stderr","")); return int(m[-1]) if m else None
def outcome(r):
    if r.get("result") is None: return "NOREPLY"
    try: d=json.loads(r["result"])
    except Exception: return "ERR:"+r["result"][:150] if r["is_error"] else "text"
    if r["is_error"]: return "ERR:"+str(d.get("error",d))[:200]
    if "needs_choice" in d: return "needs_choice:"+";".join(f"{s.get('slot')}[{s.get('status','')}]" for s in d["needs_choice"])[:200]
    if "count" in d:
        s=f"count={d['count']}"
        ra=d.get("resolved_as",{}); sl=ra.get("slots") if isinstance(ra,dict) else None
        if sl: s+=" "+";".join(f"{x.get('guess')}->{x.get('label') or x.get('name')}" + (f" no_match={x['no_match']}" if x.get('no_match') else "") + (f" other={[o.get('label') or 'ambiguous' for o in x['other_match']]}" if x.get('other_match') else "") for x in sl)
        if d.get("empty"): s+=" EMPTY"
        return s[:330]
    if "status" in d: return f"status={d['status']} "+",".join(f"{c.get('name')}({c.get('match')})" for c in d.get("candidates",[])[:5])
    if "entities" in d: return "scene:"+",".join(e.get("name","?") for e in d["entities"])+f" complete={d.get('complete')} unresolved={len(d.get('unresolved',[]))}"
    if "remembered" in d or "forgotten" in d: return "remember ok facts="+str(d.get("memory",{}).get("facts"))+(" dry" if d.get("dry_run") else "")
    return "keys:"+",".join(sorted(d.keys()))[:120]
if __name__=="__main__":
    run=sys.argv[1]; rows=load(run)
    for i,r in enumerate(rows):
        print(i,r["base"],r["tool"],r["ms"],server_ms(r),len(r.get("result") or ""),json.dumps(r["arguments"],ensure_ascii=False)[:260] if r["arguments"] is not None else "", "=>",outcome(r))
    q=[r for r in rows if r["tool"]!="tools"]
    print("calls",len(rows),"non-tools",len(q),"bytes",sum(len(r.get("result") or "") for r in q),"wall median",st.median(r["ms"] for r in q),"max",max(r["ms"] for r in q),"server median",st.median(x for x in map(server_ms,q) if x is not None),"max",max(x for x in map(server_ms,q) if x is not None), "errors",sum(1 for r in q if r["is_error"]))

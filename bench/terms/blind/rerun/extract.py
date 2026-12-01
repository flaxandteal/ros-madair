#!/usr/bin/env python3
# Pull each participant's transcript: model, every tool call it made, final report.
import json,glob,os,re,sys,collections
B="/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-rerun"
root=os.path.expanduser("~/.claude/projects/-home-philtweir-C-d-Oscailte-AonachResponder/5e4ead5e-7188-4a94-a5d2-d68b2144e3db")
for f in glob.glob(root+"/**/agent-*.jsonl",recursive=True):
    first=open(f).readline()
    m=re.search(r"blind-rerun/runs/([\w-]+)/kb",first)
    if not m or '"type":"user"' not in first.replace(" ",""): continue
    try:
        if "You are a test subject" not in json.loads(first)["message"]["content"][:40]: continue
    except Exception: continue
    run=m.group(1); models=collections.Counter(); tools=[]; report=None; usage=collections.Counter(); other=[]
    for l in open(f):
        d=json.loads(l); msg=d.get("message",{})
        if msg.get("model"): models[msg["model"]]+=1
        u=msg.get("usage") or {}
        if d.get("type")=="assistant":
            for k in ("input_tokens","output_tokens","cache_read_input_tokens","cache_creation_input_tokens"): usage[k]+=u.get(k,0)
        c=msg.get("content")
        if isinstance(c,list):
            for b in c:
                if b.get("type")=="tool_use":
                    if b["name"]=="SubagentHandback": report=b["input"]["message"]
                    else:
                        tools.append((b["name"],json.dumps(b["input"],ensure_ascii=False)))
                        cmd=b["input"].get("command","") if b["name"]=="Bash" else None
                        if cmd is None or not all(("/runs/%s/kb"%run in seg) or seg.strip()=="" or re.match(r"^\s*(KB=|echo|cd |#|for |do$|done|kb\(\)|\}|\{)",seg) for seg in re.split(r"\n|;|&&",cmd)):
                            other.append((b["name"],(cmd or json.dumps(b["input"]))[:300]))
    os.makedirs(B+"/transcripts",exist_ok=True)
    json.dump({"run":run,"models":models,"tool_calls":tools,"usage":usage,"report":report,"source":f},open(f"{B}/transcripts/{run}.participant.json","w"),ensure_ascii=False,indent=1)
    if report: open(f"{B}/transcripts/{run}.report.md","w").write(report)
    print(run,dict(models),"harness tool calls",len(tools),"report",bool(report),dict(usage)); 
    for o in other: print("   CHECK:",o)

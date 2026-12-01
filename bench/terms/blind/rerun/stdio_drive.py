import json,subprocess,sys,time,os
B="/home/philtweir/Cód/Oscailte/magic/rm-bench-data/blind-rerun"
BIN=B+"/bin/ros-madair-mcp"
BASE=["--layer",B+"/world/full","--layer",B+"/world/player","--graphs",B+"/world/input/graphs"]
class S:
    def __init__(s,extra):
        s.p=subprocess.Popen([BIN]+BASE+extra,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,bufsize=1)
        s.n=0
    def raw(s,line):
        s.p.stdin.write(line+"\n"); s.p.stdin.flush(); return s.p.stdout.readline()
    def rpc(s,method,params=None):
        s.n+=1; m={"jsonrpc":"2.0","id":s.n,"method":method}
        if params is not None: m["params"]=params
        t=time.time(); r=s.raw(json.dumps(m)); ms=(time.time()-t)*1000
        return (json.loads(r) if r else None), ms
    def call(s,tool,args):
        r,ms=s.rpc("tools/call",{"name":tool,"arguments":args})
        if r is None: return None,ms,True
        res=r.get("result") or r.get("error")
        txt=res["content"][0]["text"] if isinstance(res,dict) and res.get("content") else json.dumps(res)
        return txt,ms,bool(isinstance(res,dict) and res.get("isError")) or "error" in r
    def close(s):
        s.p.stdin.close(); rc=s.p.wait(timeout=20); return rc,s.p.stderr.read()
def show(label,x): print(f"--- {label}: {str(x)[:700]}")

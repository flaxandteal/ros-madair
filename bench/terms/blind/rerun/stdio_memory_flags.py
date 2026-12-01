exec(open(__file__.replace("stdio_memory_flags.py","stdio_drive.py")).read())
import shutil
def go(label,extra,mem):
    shutil.rmtree(mem,ignore_errors=True)
    s=S(extra)
    try:
        r,ms=s.rpc("initialize",{"protocolVersion":"2025-06-18","capabilities":{}})
    except Exception as ex:
        print(label,"init failed",ex); print(s.p.stderr.read()[-600:]); return
    if r is None:
        print(label,"no init reply; exit",s.p.wait(), s.p.stderr.read()[-600:]); return
    t,ms,e=s.call("remember",{"facts":[{"about":"Maera Tolland","set":{"epithet":"the Anvil"}}]}); show(f"{label} remember err={e}",t[:600])
    t,ms,e=s.call("find",{"name":"the Anvil"}); 
    try: d=json.loads(t); show(label+" find",(d["status"],json.dumps(d.get("source",{}).get("layers"))[-400:]))
    except Exception: show(label+" find",t)
    rc,err=s.close(); print(label,"exit",rc,err[-500:])
m=B+"/runs/stdio-test/"
go("keyed",["--memory",m+"mem2","--memory-key",m+"mem2.key"],m+"mem2")
go("strict-unsigned",["--memory",m+"mem3","--strict"],m+"mem3")
go("key-without-memory",["--memory-key",m+"x.key"],m+"mem4")
open(m+"afile","w").write("x")
go("memory-is-a-file",["--memory",m+"afile"],m+"mem4")
go("memory-env",[],m+"mem5")

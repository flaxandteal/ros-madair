#!/usr/bin/env python3
"""Replay the blind test's logged tool calls against a server, in ONE session.

  replay.py <ros-madair-mcp binary> <layer dir> <graphs dir> <out.jsonl> [--model <dir>] [--base museum]

Reads calls-2026-11-30.jsonl.gz beside this file, sends every call made
against <base> (default: museum) in order, and writes one line per call:
the arguments, the reply, and the server's own per-call time (its stderr
line "ros-madair-mcp: <tool> ok in N ms"). Prints the start-up time (process
start to the reply to `initialize`).
"""
import gzip, json, os, re, subprocess, sys, time

def main():
    a = sys.argv[1:]
    if len(a) < 4:
        print(__doc__); sys.exit(2)
    binary, layer, graphs, out = a[:4]
    model, base = None, "museum"
    i = 4
    while i < len(a):
        if a[i] == "--model": model = a[i + 1]; i += 2
        elif a[i] == "--base": base = a[i + 1]; i += 2
        else: raise SystemExit("unknown argument " + a[i])
    here = os.path.dirname(os.path.abspath(__file__))
    calls = [json.loads(l) for l in gzip.open(os.path.join(here, "calls-2026-11-30.jsonl.gz"), "rt")]
    calls = [c for c in calls if c["base"] == base and c["tool"] != "tools"]
    cmd = [binary, "--layer", layer, "--graphs", graphs]
    if model:
        cmd += ["--vectors-model", model]
    t0 = time.time()
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)
    def send(m):
        p.stdin.write(json.dumps(m) + "\n"); p.stdin.flush()
    send({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}}})
    p.stdout.readline()
    start = time.time() - t0
    send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    rows = []
    for n, c in enumerate(calls, 1):
        t1 = time.time()
        send({"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": c["tool"], "arguments": c["arguments"] or {}}})
        reply = json.loads(p.stdout.readline())
        wall = (time.time() - t1) * 1000
        res = reply.get("result") or {}
        text = res["content"][0]["text"] if res.get("content") else json.dumps(reply.get("error"))
        rows.append(dict(tool=c["tool"], arguments=c["arguments"], wall_ms=round(wall, 1), reply=json.loads(text), logged=json.loads(c["result"]) if c["result"].startswith("{") else c["result"]))
    p.stdin.close()
    err = p.stderr.read()
    p.wait()
    times = [int(m) for m in re.findall(r"ros-madair-mcp: \w+ (?:ok|refused) in (\d+) ms", err)]
    for r, ms in zip(rows, times):
        r["server_ms"] = ms
    with open(out, "w") as f:
        for r in rows:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    sem = [l for l in err.splitlines() if "semantic channel" in l]
    print("start-up (process start to `initialize` reply): %.0f ms" % (start * 1000))
    if sem: print(sem[0][:300])
    print("%d calls; server time per call: median %d ms, max %d ms" % (len(rows), sorted(times)[len(times) // 2], max(times)))

if __name__ == "__main__":
    main()

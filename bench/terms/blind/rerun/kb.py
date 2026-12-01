#!/usr/bin/env python3
"""kb <base> tools | kb <base> <tool> '<json arguments>'"""
# Blind re-run wrapper (2026-12-01). One server process per call, as in the
# first blind test; every call is logged with wall time and the server's own
# stderr (which carries its per-call duration). The run directory (bases, log)
# comes from the symlink this is invoked through: <run>/kb -> this file.
import sys, json, subprocess, time, os

RUN = os.path.dirname(os.path.abspath(sys.argv[0]))
CFG = json.load(open(os.path.join(RUN, ".cfg.json")))
BASES = CFG["bases"]


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in BASES:
        print(__doc__ + "   (base: " + " | ".join(BASES) + ")")
        sys.exit(2)
    base, tool = sys.argv[1], sys.argv[2]
    msgs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize",
             "params": {"protocolVersion": "2025-06-18", "capabilities": {}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"}]
    if tool == "tools":
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
        args = None
    else:
        try:
            args = json.loads(sys.argv[3]) if len(sys.argv) > 3 and sys.argv[3].strip() else {}
        except json.JSONDecodeError as e:
            print("arguments are not valid JSON:", e)
            sys.exit(2)
        msgs.append({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                     "params": {"name": tool, "arguments": args}})
    t0 = time.time()
    p = subprocess.run([CFG["bin"]] + BASES[base],
                       input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True)
    ms = round((time.time() - t0) * 1000)
    out = None
    for line in p.stdout.splitlines():
        try:
            d = json.loads(line)
        except Exception:
            continue
        if d.get("id") == 2:
            out = d
    rec = {"t": round(time.time(), 2), "ms": ms, "base": base, "tool": tool, "arguments": args,
           "exit": p.returncode, "stderr": p.stderr[-2000:]}
    if out is None:
        print("no reply from the server")
        rec.update(is_error=True, result=None, raw_stdout=p.stdout[-2000:])
        with open(os.path.join(RUN, "calls.jsonl"), "a") as f:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
        sys.exit(1)
    res = out.get("result", out.get("error"))
    text = res["content"][0]["text"] if isinstance(res, dict) and res.get("content") else json.dumps(res, ensure_ascii=False)
    if tool == "tools":
        init = [json.loads(l) for l in p.stdout.splitlines() if l.startswith("{")][0]
        print("SERVER INSTRUCTIONS:\n" + init["result"].get("instructions", "") + "\n\nTOOLS:")
    print(text)
    rec.update(is_error=bool(isinstance(res, dict) and res.get("isError")) or "error" in out, result=text)
    with open(os.path.join(RUN, "calls.jsonl"), "a") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


main()

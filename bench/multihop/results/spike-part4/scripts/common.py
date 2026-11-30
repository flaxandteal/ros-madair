"""Shared helpers for the Part 4 spike: servers, views, query/seed preparation."""
import hashlib
import json
import os
import re
import socket
import subprocess
import sys
import time
import urllib.request

REPO = "/home/philtweir/Cód/Oscailte/magic/RosMadair-sandbox-parquet"
DATA = "/home/philtweir/Cód/Oscailte/magic/rm-bench-data"
SPIKE = f"{DATA}/spike-part4"
ORIGIN_SERVER = f"{REPO}/bench/multihop/range_log_server.py"   # used unmodified
PROXY = f"{SPIKE}/scripts/verifying_proxy.py"
LOWERED = f"{REPO}/bench/multihop/queries/lowered"
QUERIES = ["Q3", "Q4", "Q7", "F1", "C1", "C2"]
VIEWS = {"edges": "edges_", "edges_rev": "redges_", "tiles": "tiles_",
         "concept_index": "concepts_", "grid": "grid_", "resources": "resources_"}
SELF_SUB = "SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF'"
THREADS = 4


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def wait_port(port, proc, timeout=15):
    t0 = time.time()
    while time.time() - t0 < timeout:
        if proc.poll() is not None:
            raise RuntimeError(f"server on {port} exited: {proc.returncode}")
        try:
            socket.create_connection(("127.0.0.1", port), timeout=0.2).close()
            return
        except OSError:
            time.sleep(0.05)
    raise RuntimeError(f"server on {port} did not start")


def start_origin(directory, log_path, nodelay=True):
    port = free_port()
    if os.path.exists(log_path):
        os.remove(log_path)
    script = f"{SPIKE}/scripts/origin_nodelay.py" if nodelay else ORIGIN_SERVER
    p = subprocess.Popen([sys.executable, "-I", "-B", script, str(port), directory, log_path],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=SPIKE)
    wait_port(port, p)
    return p, port


def start_proxy(origin_port, commit_path, log_path):
    port = free_port()
    if os.path.exists(log_path):
        os.remove(log_path)
    p = subprocess.Popen([sys.executable, "-I", PROXY, str(port),
                          f"http://127.0.0.1:{origin_port}/", commit_path, log_path],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=SPIKE)
    wait_port(port, p)
    return p, port


def stop(*procs):
    for p in procs:
        if p and p.poll() is None:
            p.terminate()
    for p in procs:
        if p:
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()


def http_json(port, path):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=30) as r:
        return json.loads(r.read() or b"{}")


class LogTail:
    """Read the JSONL lines appended to a log since the last call."""

    def __init__(self, path):
        self.path, self.pos = path, 0

    def take(self):
        with open(self.path) as fh:
            fh.seek(self.pos)
            data = fh.read()
            # only consume whole lines
            cut = data.rfind("\n") + 1
            self.pos += len(data[:cut].encode())
        return [json.loads(x) for x in data[:cut].splitlines() if x.strip()]


def summarise(recs):
    gets = [r for r in recs if r.get("method") == "GET"]
    heads = [r for r in recs if r.get("method") == "HEAD"]
    return {"requests": len(gets) + len(heads), "get": len(gets), "head": len(heads),
            "bytes": sum(r.get("bytes", 0) for r in gets),
            "header_bytes": sum(r.get("header_bytes", 0) for r in gets + heads),
            "files": len({r["path"] for r in gets})}


def file_names(head):
    return sorted(n for n in os.listdir(head) if n.endswith(".parquet"))


def view_sql(names, port):
    out = []
    for view, pre in VIEWS.items():
        urls = ", ".join(f"'http://127.0.0.1:{port}/{n}'" for n in names if n.startswith(pre))
        out.append(f"CREATE OR REPLACE VIEW {view} AS SELECT * FROM read_parquet([{urls}])")
    return out


def load_queries(corpus):
    """-> {query: [(seed_label, sql), ...]} with seeds spliced per the lead's rules."""
    seeds = json.load(open(f"{corpus}/seeds.json"))
    frontier = json.load(open(f"{corpus}/frontier.json"))
    params = json.load(open(f"{corpus}/params.json"))
    out = {}
    for q in QUERIES:
        text = open(f"{LOWERED}/{q}.sql").read()
        m = re.search(r'seed Some\("([^"]+)"\)', text)
        hdr_seed = m.group(1) if m else None
        body = "\n".join(l for l in text.splitlines() if not l.startswith("--"))
        runs = []
        if q == "C1":
            b = params["C1"]["bbox"]
            new = (f"geo_min_lng > {b['max_lng']!r} OR geo_max_lng < {b['min_lng']!r} OR "
                   f"geo_min_lat > {b['max_lat']!r} OR geo_max_lat < {b['min_lat']!r}")
            sql, n = re.subn(r"geo_min_lng > \S+ OR geo_max_lng < \S+ OR geo_min_lat > \S+ OR "
                             r"geo_max_lat < [0-9.eE+-]+", new, body)
            assert n == 1
            runs.append(("bbox", sql))
        else:
            if q == "F1":   # one seed per frontier bucket (fan-out 1, 10, 100, ...), max 5
                ss = [(f"b{b['bucket']}:{b['seeds'][0]}", b["seeds"][0])
                      for b in frontier["F1"]["buckets"][:5]]
            else:
                ss = [(s, s) for s in seeds[q][:5]]
            for label, s in ss:
                if SELF_SUB in body:
                    sql = body.replace(SELF_SUB, f"SELECT '{s}' AS resource_id")
                else:
                    assert hdr_seed and hdr_seed in body, q
                    sql = body.replace(hdr_seed, s)
                assert "$SELF" not in sql
                runs.append((label, sql))
        out[q] = runs
    return out, params


def answer_digest(rows):
    rows = sorted(tuple("" if v is None else str(v) for v in r) for r in rows)
    return len(rows), hashlib.sha256(repr(rows).encode()).hexdigest()[:16]

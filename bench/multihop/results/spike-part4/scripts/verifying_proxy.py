#!/usr/bin/env python3
"""Spike Part 4: verifying range proxy in front of DuckDB httpfs.

usage: verifying_proxy.py <port> <origin_base_url> <commitments.json> <request_log.jsonl>

For every incoming GET with a Range it maps the range to the committed segments that
overlap it, fetches the missing segments WHOLE from the origin (adjacent missing segments
coalesced into one upstream Range request), checks sha256 of each against the commitment,
caches verified segments in memory and answers with exactly the requested bytes.
Nothing that has not been verified is ever written to the client: on any mismatch
(hash, short/long body, wrong status) the reply is 502 with no data bytes.

HEAD is answered from the commitment alone (the signed file size), with no origin trip.
Paths not in the commitment are 404 (a reader may only touch committed files).

Control endpoints:  GET /__stats  -> JSON counters;  GET /__reset -> drop cache + counters.
Stdlib only. Binds 127.0.0.1.
"""
import bisect
import hashlib
import http.client
import http.server
import json
import socket
import sys
import threading
import time
import urllib.parse

COMMIT = {}        # path -> {"size", "offs": [..], "segs": [(off, len, hexhash, kind)]}
CACHE = {}         # (path, idx) -> bytes
INFLIGHT = set()   # (path, idx)
COND = threading.Condition()
STATS = {}
LOG_FH = None
LOG_LOCK = threading.Lock()
ORIGIN = None      # (host, port, base_path)
TLS = threading.local()


def reset():
    with COND:
        CACHE.clear()
        STATS.clear()
        STATS.update(up_requests=0, up_bytes=0, hash_s=0.0, hash_bytes=0, segs_verified=0,
                     client_requests=0, client_bytes=0, head_requests=0, failures=0,
                     cache_hit_requests=0, up_s=0.0)


def log(rec):
    rec["t"] = time.time()
    with LOG_LOCK:
        LOG_FH.write(json.dumps(rec) + "\n")


class VerifyError(Exception):
    pass


def origin_get(path, start, end):
    """One upstream range request; returns body bytes. Keep-alive per proxy thread."""
    host, port, base = ORIGIN
    for attempt in (0, 1):
        conn = getattr(TLS, "conn", None)
        if conn is None:
            conn = TLS.conn = http.client.HTTPConnection(host, port, timeout=60)
            conn.connect()
            conn.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            conn.request("GET", base + path, headers={"Range": f"bytes={start}-{end}"})
            resp = conn.getresponse()
            body = resp.read()
            break
        except (http.client.HTTPException, OSError):
            conn.close()
            TLS.conn = None
            if attempt:
                raise VerifyError("origin unreachable")
    if resp.status != 206:
        raise VerifyError(f"origin status {resp.status} for {path} bytes={start}-{end}")
    if len(body) != end - start + 1:
        raise VerifyError(f"origin returned {len(body)} bytes, wanted {end - start + 1} "
                          f"for {path} bytes={start}-{end}")
    return body


def get_range(path, start, end):
    """Return verified bytes [start, end] (inclusive) of a committed file."""
    c = COMMIT[path]
    offs, segs = c["offs"], c["segs"]
    i0 = bisect.bisect_right(offs, start) - 1
    i1 = bisect.bisect_right(offs, end) - 1
    need = range(i0, i1 + 1)
    with COND:
        while True:
            mine = [i for i in need if (path, i) not in CACHE and (path, i) not in INFLIGHT]
            if mine:
                INFLIGHT.update((path, i) for i in mine)
                break
            if all((path, i) in CACHE for i in need):
                STATS["cache_hit_requests"] += 1
                break
            COND.wait()
    if mine:
        try:
            # coalesce adjacent missing segments into runs
            runs, run = [], [mine[0]]
            for i in mine[1:]:
                if i == run[-1] + 1:
                    run.append(i)
                else:
                    runs.append(run)
                    run = [i]
            runs.append(run)
            verified = {}
            n_up = up_bytes = 0
            t_hash = t_up = 0.0
            hash_bytes = 0
            for run in runs:
                r0 = segs[run[0]][0]
                r1 = segs[run[-1]][0] + segs[run[-1]][1] - 1
                t0 = time.perf_counter()
                body = origin_get(path, r0, r1)
                t_up += time.perf_counter() - t0
                n_up += 1
                up_bytes += len(body)
                mv = memoryview(body)
                for i in run:
                    off, ln, hx, _kind = segs[i]
                    piece = mv[off - r0: off - r0 + ln]
                    t0 = time.perf_counter()
                    ok = hashlib.sha256(piece).hexdigest() == hx
                    t_hash += time.perf_counter() - t0
                    hash_bytes += ln
                    if not ok:
                        raise VerifyError(f"hash mismatch {path} segment {i} "
                                          f"({_kind} off={off} len={ln})")
                    verified[(path, i)] = bytes(piece)
        except VerifyError:
            with COND:
                STATS["failures"] += 1
                INFLIGHT.difference_update((path, i) for i in mine)
                COND.notify_all()
            raise
        with COND:
            CACHE.update(verified)
            INFLIGHT.difference_update((path, i) for i in mine)
            STATS["up_requests"] += n_up
            STATS["up_bytes"] += up_bytes
            STATS["hash_s"] += t_hash
            STATS["up_s"] += t_up
            STATS["hash_bytes"] += hash_bytes
            STATS["segs_verified"] += len(verified)
            COND.notify_all()
        # another thread's segments may still be in flight (or have failed)
        with COND:
            while not all((path, i) in CACHE for i in need):
                if not any((path, i) in INFLIGHT for i in need):
                    raise VerifyError(f"a concurrent fetch of {path} failed verification")
                COND.wait()
    with COND:
        parts = [CACHE[(path, i)] for i in need]
    buf = b"".join(parts) if len(parts) > 1 else parts[0]
    base = segs[i0][0]
    return buf[start - base: end - base + 1]


LAST_MODIFIED = "Thu, 01 Jan 2026 00:00:00 GMT"   # constant: the commitment is the version


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True
    wbufsize = 256 * 1024       # headers + body leave in one write

    def _validators(self, c):
        # DuckDB's external file cache only keeps remote blocks it can re-validate (ETag /
        # Last-Modified from HEAD). The Merkle root of the signed commitment is the ideal ETag.
        return [("ETag", '"%s"' % c["root"]), ("Last-Modified", LAST_MODIFIED)]

    def log_message(self, *a):
        pass

    def _send(self, status, body=b"", headers=()):
        self.send_response(status)
        for k, v in headers:
            self.send_header(k, v)
        if not any(k == "Content-Length" for k, _ in headers):
            self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)
        self.wfile.flush()

    def _name(self):
        return urllib.parse.unquote(urllib.parse.urlsplit(self.path).path).lstrip("/")

    def do_HEAD(self):
        name = self._name()
        c = COMMIT.get(name)
        with COND:
            STATS["head_requests"] += 1
        log({"method": "HEAD", "path": name, "range": self.headers.get("Range"),
             "status": 200 if c else 404})
        if c is None:
            return self._send(404)
        self._send(200, headers=[("Content-Type", "application/octet-stream"),
                                 ("Content-Length", str(c["size"])),
                                 ("Accept-Ranges", "bytes")] + self._validators(c))

    def do_GET(self):
        if self.path == "/__stats":
            with COND:
                s = dict(STATS, cache_segments=len(CACHE),
                         cache_bytes=sum(len(v) for v in CACHE.values()))
            return self._send(200, json.dumps(s).encode())
        if self.path == "/__reset":
            reset()
            return self._send(200, b"{}")
        name = self._name()
        c = COMMIT.get(name)
        rh = self.headers.get("Range")
        if c is None:
            log({"method": "GET", "path": name, "range": rh, "status": 404})
            return self._send(404)
        size = c["size"]
        kind = "none"
        try:
            if rh is None:
                start, end = 0, size - 1
            else:
                spec = rh.strip()
                if not spec.startswith("bytes=") or "," in spec:
                    raise ValueError
                a, b = spec[6:].split("-")
                if a == "":
                    kind = "suffix"
                    start, end = max(0, size - int(b)), size - 1
                elif b == "":
                    kind = "open"
                    start, end = int(a), size - 1
                else:
                    kind = "closed"
                    start, end = int(a), min(int(b), size - 1)
                if start > end or start >= size:
                    raise ValueError
        except ValueError:
            log({"method": "GET", "path": name, "range": rh, "status": 416})
            return self._send(416, headers=[("Content-Range", f"bytes */{size}")])
        try:
            data = get_range(name, start, end)
        except VerifyError as e:
            log({"method": "GET", "path": name, "range": rh, "status": 502, "error": str(e)})
            return self._send(502, f"INTEGRITY FAILURE: {e}\n".encode(),
                              headers=[("X-Integrity-Failure", "1")])
        with COND:
            STATS["client_requests"] += 1
            STATS["client_bytes"] += len(data)
        log({"method": "GET", "path": name, "range": rh, "status": 206 if rh else 200,
             "bytes": len(data), "start": start, "end": end, "range_kind": kind})
        if rh is None:
            return self._send(200, data, headers=[("Content-Type", "application/octet-stream"),
                                                  ("Accept-Ranges", "bytes")] + self._validators(c))
        self._send(206, data, headers=[("Content-Type", "application/octet-stream"),
                                       ("Content-Range", f"bytes {start}-{end}/{size}"),
                                       ("Accept-Ranges", "bytes")] + self._validators(c))


def load_commit(path):
    doc = json.load(open(path))
    for name, f in doc["files"].items():
        segs = [(s[0], s[1], s[2], s[3]) for s in f["segments"]]
        pos = 0
        for s in segs:  # the reader re-checks the tiling; it must not trust the list shape
            assert s[0] == pos and s[1] > 0, f"commitment for {name} does not tile"
            pos += s[1]
        assert pos == f["size"]
        COMMIT[name] = {"size": f["size"], "root": f["merkle_root"], "offs": [s[0] for s in segs], "segs": segs}
    return doc.get("granularity")


def main():
    global LOG_FH, ORIGIN
    port, origin, commit, logp = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
    u = urllib.parse.urlsplit(origin)
    ORIGIN = (u.hostname, u.port, u.path.rstrip("/") + "/")
    gran = load_commit(commit)
    LOG_FH = open(logp, "a", buffering=1)
    reset()
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.daemon_threads = True
    print(f"verifying proxy ({gran}) on http://127.0.0.1:{port} -> {origin}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()

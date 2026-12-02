#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Serve a directory as a static host does: Range requests (single `bytes=a-b`,
`a-`, `-n`), `index.html` for a directory, the query string ignored, and one JSON
line per request to a log. For previewing the review site locally and for
verify.mjs; `bench/multihop/range_log_server.py` is the same idea without the
directory index.

    serve.py <port> <directory> [<log.jsonl>]

To preview as GitHub Pages serves a project (`/<repo>/`), make <directory> a
folder that holds the site under the repo's name.
"""
import http.server, json, mimetypes, os, sys, threading, time, urllib.parse

PORT, ROOT = int(sys.argv[1]), os.path.realpath(sys.argv[2])
LOG = open(sys.argv[3], "a", buffering=1) if len(sys.argv) > 3 else None
LOCK = threading.Lock()
mimetypes.add_type("application/wasm", ".wasm")
mimetypes.add_type("text/javascript", ".js")
mimetypes.add_type("text/javascript", ".mjs")


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def note(self, status, sent, size=None):
        if LOG:
            with LOCK:
                LOG.write(json.dumps({"t": time.time(), "method": self.command, "path": self.path, "range": self.headers.get("Range"),
                                      "status": status, "bytes": sent, "file_size": size}) + "\n")

    def plain(self, status, text=""):
        body = text.encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)
        self.note(status, len(body))

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        rel = urllib.parse.unquote(urllib.parse.urlsplit(self.path).path).lstrip("/")
        path = os.path.realpath(os.path.join(ROOT, rel))
        if os.path.isdir(path):
            if not urllib.parse.urlsplit(self.path).path.endswith("/"):
                self.send_response(301)
                self.send_header("Location", urllib.parse.urlsplit(self.path).path + "/")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return self.note(301, 0)
            path = os.path.join(path, "index.html")
        if not os.path.isfile(path):
            return self.plain(404, "Not found")
        size = os.path.getsize(path)
        lo, hi, status = 0, size - 1, 200
        rng = self.headers.get("Range")
        if rng and rng.startswith("bytes=") and "," not in rng:
            a, _, b = rng[6:].partition("-")
            try:
                if a == "":
                    lo = max(0, size - int(b))
                else:
                    lo, hi = int(a), (int(b) if b else size - 1)
            except ValueError:
                return self.plain(400, "bad range")
            hi = min(hi, size - 1)
            if lo > hi:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return self.note(416, 0, size)
            status = 206
        n = hi - lo + 1
        self.send_response(status)
        self.send_header("Content-Type", mimetypes.guess_type(path)[0] or "application/octet-stream")
        self.send_header("Content-Length", str(n))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Cache-Control", "no-store")
        if status == 206:
            self.send_header("Content-Range", f"bytes {lo}-{hi}/{size}")
        self.end_headers()
        self.note(status, 0 if self.command == "HEAD" else n, size)
        if self.command != "HEAD":
            with open(path, "rb") as f:
                f.seek(lo)
                left = n
                while left:
                    chunk = f.read(min(1 << 16, left))
                    if not chunk:
                        break
                    try:
                        self.wfile.write(chunk)
                    except (BrokenPipeError, ConnectionResetError):
                        return
                    left -= len(chunk)


http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()

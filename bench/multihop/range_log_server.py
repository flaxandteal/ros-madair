#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Range-capable static server that LOGS every request — WP0.3 ground truth.

Extended from `example/serve.py`: same Range handling (single `bytes=a-b`, `a-`, and
suffix `-n`), plus

  * threaded (DuckDB httpfs issues parallel requests);
  * one JSON line per request to the log file:
      {"t": epoch_s, "method": "GET"|"HEAD", "path": "/edges_x.parquet",
       "range": "bytes=0-99" | null, "status": 206, "bytes": <body bytes sent>,
       "header_bytes": <status line + response header bytes>, "file_size": <size>}
    `bytes` counts the body only; `header_bytes` is measured from the header buffer
    as flushed (so it includes the CORS / cache headers this server adds). Each line
    is written after the headers are flushed and before the body is sent.
  * markers: `GET /__mark/<label>` writes {"mark": "<label>", "t": ...} and returns 204,
    so a client can bracket phases (open / hop k / query) in the log without any
    out-of-band channel.

usage: range_log_server.py <port> <directory> <log.jsonl>
"""

import http.server
import io
import json
import os
import sys
import threading
import time
import urllib.parse

LOG_LOCK = threading.Lock()
LOG_FH = None


def log(rec):
    rec["t"] = time.time()
    line = json.dumps(rec)
    with LOG_LOCK:
        LOG_FH.write(line + "\n")
        LOG_FH.flush()


class LoggingRangeHandler(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"  # keep-alive, like a CDN; Content-Length is always set

    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".json": "application/json",
        ".parquet": "application/octet-stream",
    }

    def log_message(self, *args):  # silence stderr access log; the JSONL is the log
        pass

    def flush_headers(self):
        buf = getattr(self, "_headers_buffer", None)
        self._hdr_bytes = sum(len(x) for x in buf) if buf else 0
        super().flush_headers()

    def _log_req(self, rec):
        rec["header_bytes"] = getattr(self, "_hdr_bytes", 0)
        log(rec)

    def _mark(self):
        label = urllib.parse.unquote(self.path[len("/__mark/"):])
        log({"mark": label})
        self.send_response(204)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        if self.path.startswith("/__mark/"):
            return self._mark()
        f = self.send_head()
        if f:
            try:
                self.copyfile(f, self.wfile)
            finally:
                f.close()

    def do_HEAD(self):
        f = self.send_head()
        if f:
            f.close()

    def send_head(self):
        path = self.translate_path(self.path)
        method = self.command
        if not os.path.isfile(path):
            self.send_error(404, "Not found")
            self._log_req({"method": method, "path": self.path, "range": None, "status": 404,
                           "bytes": 0, "file_size": None})
            return None
        file_size = os.path.getsize(path)
        range_header = self.headers.get("Range")
        if range_header is None:
            body = 0 if method == "HEAD" else file_size
            self.send_response(200)
            self.send_header("Content-Type", self.guess_type(path))
            self.send_header("Content-Length", str(file_size))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Last-Modified", self.date_time_string(int(os.path.getmtime(path))))
            self.end_headers()
            self._log_req({"method": method, "path": self.path, "range": None, "status": 200,
                           "bytes": body, "file_size": file_size})
            return open(path, "rb")
        try:
            spec = range_header.strip().replace("bytes=", "")
            if "," in spec:
                raise ValueError("multi-range not supported")
            start_str, end_str = spec.split("-")
            if start_str == "":  # suffix range: last N bytes
                n = int(end_str)
                start, end = max(0, file_size - n), file_size - 1
            else:
                start = int(start_str)
                end = int(end_str) if end_str else file_size - 1
            end = min(end, file_size - 1)
            length = end - start + 1
            if start >= file_size or length <= 0:
                raise ValueError("unsatisfiable")
        except (ValueError, IndexError):
            self.send_error(416, "Invalid range")
            self._log_req({"method": method, "path": self.path, "range": range_header,
                           "status": 416, "bytes": 0, "file_size": file_size})
            return None
        with open(path, "rb") as fh:
            fh.seek(start)
            data = fh.read(length) if method != "HEAD" else b""
        self.send_response(206)
        self.send_header("Content-Type", self.guess_type(path))
        self.send_header("Content-Length", str(length))
        self.send_header("Content-Range", f"bytes {start}-{end}/{file_size}")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Last-Modified", self.date_time_string(int(os.path.getmtime(path))))
        self.end_headers()
        self._log_req({"method": method, "path": self.path, "range": range_header, "status": 206,
                       "bytes": len(data), "file_size": file_size})
        return io.BytesIO(data)

    def end_headers(self):
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Range")
        self.send_header("Access-Control-Expose-Headers", "Content-Range")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


def main():
    global LOG_FH
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    port, directory, log_path = int(sys.argv[1]), sys.argv[2], os.path.abspath(sys.argv[3])
    LOG_FH = open(log_path, "a", buffering=1)
    os.chdir(directory)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), LoggingRangeHandler)
    server.daemon_threads = True
    print(f"Serving {os.getcwd()} on http://127.0.0.1:{port}  log -> {log_path}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()

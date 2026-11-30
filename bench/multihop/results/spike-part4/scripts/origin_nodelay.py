#!/usr/bin/env python3
"""The repo's range_log_server.py, unmodified, with TCP_NODELAY on accepted sockets.
(http.server sends headers and body as two writes; with Nagle + delayed ACK on loopback that
adds milliseconds per request and would be charged to whoever makes more requests.)
usage: origin_nodelay.py <port> <directory> <log.jsonl>"""
import importlib.util
import sys
sys.dont_write_bytecode = True   # never drop a __pycache__ into the git repo
SRC = "/home/philtweir/Cód/Oscailte/magic/RosMadair-sandbox-parquet/bench/multihop/range_log_server.py"
spec = importlib.util.spec_from_file_location("range_log_server", SRC)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.LoggingRangeHandler.disable_nagle_algorithm = True
mod.main()

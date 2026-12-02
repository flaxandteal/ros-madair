"""Shared paths for the fact-vector probe. Data lives outside the repository:
RM_BENCH_DATA, else ../rm-bench-data beside the repository (as bench/mcp-scene/session does)."""
import os
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
DATA = os.environ.get("RM_BENCH_DATA", os.path.abspath(os.path.join(REPO, "..", "rm-bench-data")))
OUT = os.path.join(DATA, "memory-probes", "fact-vectors")
HEAD = os.path.join(DATA, "cairn-session", "heads", "player")
GRAPHS = os.path.join(DATA, "cairn-session", "graphs-player")
RUNS = os.path.join(DATA, "cairn-session-2", "runs")
MODEL = os.environ.get("RM_EMBED_MODEL", os.path.join(DATA, "term-vectors", "model", "bge-small-en-v1.5"))
LAYERS = ["cap-wren", "cap-corvin", "cap-isolde", "fields-wren", "fields-corvin", "fields-isolde"]

-- C2 (SQL/PGQ): one pattern per predicate whose target model is Building (SPEC schema:
-- lives_at, holds_keys_for, covers; run.py checks the corpus has no others), unioned in SQL.
-- DuckPGQ has no label-free / label-alternation edge pattern usable here.
SELECT id FROM GRAPH_TABLE (hop MATCH (s:Building WHERE s.id = '{seed}')<-[e:e_lives_at]-(r:Person) COLUMNS (r.id AS id))
UNION
SELECT id FROM GRAPH_TABLE (hop MATCH (s:Building WHERE s.id = '{seed}')<-[e:e_holds_keys_for]-(r:Organisation) COLUMNS (r.id AS id))
UNION
SELECT id FROM GRAPH_TABLE (hop MATCH (s:Building WHERE s.id = '{seed}')<-[e:e_covers]-(r:Policy) COLUMNS (r.id AS id))

-- Q1 (SQL/PGQ): ANY SHORTEST reachability, 1..4 hops. Seed is never returned (its shortest path is length 0).
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH p = ANY SHORTEST (s:Lemma WHERE s.id = '{seed}')-[e:e_see_also]->{1,4}(l:Lemma)
  COLUMNS (l.id AS id))

-- Q2 (SQL/PGQ): ANY SHORTEST over derived_from 1..10, then SQL anti-join keeps the root
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH p = ANY SHORTEST (s:Lemma WHERE s.id = '{seed}')-[e:e_derived_from]->{1,10}(l:Lemma)
  COLUMNS (l.id AS id))
WHERE NOT EXISTS (SELECT 1 FROM e_derived_from x WHERE x.src = id)

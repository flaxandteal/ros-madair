-- Q5 (SQL/PGQ): ANY SHORTEST over parent 1..8, then SQL anti-join keeps the root
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH p = ANY SHORTEST (s:Organisation WHERE s.id = '{seed}')-[e:e_parent]->{1,8}(a:Organisation)
  COLUMNS (a.id AS id))
WHERE NOT EXISTS (SELECT 1 FROM e_parent x WHERE x.src = id)

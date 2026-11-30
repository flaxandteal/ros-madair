-- Q1 (plain SQL, recursive CTE): BFS by depth, 1..4, seed excluded
WITH RECURSIVE r(id, d) AS (
  SELECT tgt, 1 FROM e_see_also WHERE src = '{seed}'
  UNION
  SELECT e.tgt, r.d + 1 FROM r JOIN e_see_also e ON e.src = r.id WHERE r.d < 4
)
SELECT DISTINCT id FROM r WHERE id <> '{seed}'

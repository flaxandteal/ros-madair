-- Q5 (plain SQL, recursive CTE): ancestors 1..8, keep the root
WITH RECURSIVE r(id, d) AS (
  SELECT tgt, 1 FROM e_parent WHERE src = '{seed}'
  UNION
  SELECT e.tgt, r.d + 1 FROM r JOIN e_parent e ON e.src = r.id WHERE r.d < 8
)
SELECT DISTINCT id FROM r WHERE NOT EXISTS (SELECT 1 FROM e_parent x WHERE x.src = r.id)

-- Q2 (plain SQL, recursive CTE): chain 1..10, keep the root
WITH RECURSIVE r(id, d) AS (
  SELECT tgt, 1 FROM e_derived_from WHERE src = '{seed}'
  UNION
  SELECT e.tgt, r.d + 1 FROM r JOIN e_derived_from e ON e.src = r.id WHERE r.d < 10
)
SELECT DISTINCT id FROM r WHERE NOT EXISTS (SELECT 1 FROM e_derived_from x WHERE x.src = r.id)

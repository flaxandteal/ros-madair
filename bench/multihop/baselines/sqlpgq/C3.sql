-- C3 (SQL/PGQ): pattern + SQL aggregate
SELECT org AS id, count(DISTINCT person) AS n FROM GRAPH_TABLE (hop
  MATCH (b:Building)-[k:e_keyholder]->(p:Person)-[m:e_member_of]->(o:Organisation)
  COLUMNS (o.id AS org, p.id AS person))
GROUP BY org

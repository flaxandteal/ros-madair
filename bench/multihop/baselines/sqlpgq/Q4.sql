-- Q4 (SQL/PGQ): fixed 3-hop pattern, seed excluded
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (s:Building WHERE s.id = '{seed}')-[a:e_keyholder]->(p:Person)-[b:e_member_of]->(o:Organisation)-[c:e_holds_keys_for]->(t:Building)
  COLUMNS (t.id AS id))
WHERE id <> '{seed}'

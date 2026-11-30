-- Q7 (SQL/PGQ): fixed 3-hop pattern, first hop reversed
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (s:Building WHERE s.id = '{seed}')<-[a:e_lives_at]-(p:Person)-[b:e_carer]->(c:Person)-[d:e_lives_at]->(t:Building)
  COLUMNS (t.id AS id))

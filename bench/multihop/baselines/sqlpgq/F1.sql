-- F1 (SQL/PGQ): fixed 3-hop pattern, first hop reversed
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (o:Organisation WHERE o.id = '{seed}')<-[a:e_member_of]-(m:Person)-[b:e_lives_at]->(x:Building)-[c:e_keyholder]->(k:Person)
  COLUMNS (k.id AS id))

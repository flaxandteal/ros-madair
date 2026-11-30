-- Q6 (SQL/PGQ): fixed 4-hop pattern (homomorphism semantics: the seed's own policy is included)
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (s:Building WHERE s.id = '{seed}')-[a:e_insured_by]->(p:Policy)-[b:e_insurer]->(o:Organisation)<-[c:e_insurer]-(q:Policy)-[d:e_covers]->(t:Building WHERE t.role = 'Shelter')
  COLUMNS (t.id AS id))

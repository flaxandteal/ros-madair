-- Q3 (SQL/PGQ): fixed 4-hop pattern
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (s:Lemma WHERE s.id = '{seed}')-[a:e_sense]->(x:Sense)-[b:e_gloss]->(y:Sense)-[c:e_example]->(z:Example)-[d:e_contributor]->(p:Person)
  COLUMNS (p.id AS id))

-- F2 (SQL/PGQ): bbox-filtered vertex pattern, then 2 hops
SELECT DISTINCT id FROM GRAPH_TABLE (hop
  MATCH (b:Building WHERE b.lng >= {minx} AND b.lng <= {maxx} AND b.lat >= {miny} AND b.lat <= {maxy})-[k:e_keyholder]->(p:Person)-[m:e_member_of]->(o:Organisation)
  COLUMNS (o.id AS id))

-- C1 (SQL/PGQ): single-vertex pattern with filter
SELECT id FROM GRAPH_TABLE (hop
  MATCH (b:Building WHERE b.role = 'Shelter' AND b.lng >= {minx} AND b.lng <= {maxx} AND b.lat >= {miny} AND b.lat <= {maxy})
  COLUMNS (b.id AS id))

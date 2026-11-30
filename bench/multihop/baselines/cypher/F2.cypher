// F2: Buildings in a bbox (any role, inclusive bounds as C1, POINT INDEX on b.location)
// -> keyholder -> member_of; distinct Organisations
MATCH (b:Building)
WHERE point.withinBBox(b.location, point({longitude: $minx, latitude: $miny}), point({longitude: $maxx, latitude: $maxy}))
MATCH (b)-[:keyholder]->(:Person)-[:member_of]->(o:Organisation)
RETURN DISTINCT o.id AS id

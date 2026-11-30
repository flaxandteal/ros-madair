// C1: Buildings with role = Shelter in a fixed bbox (inclusive bounds).
// Spatial predicate on the indexed point property (POINT INDEX idx_Building_location);
// the composite RANGE index (role, lng) is also present and the planner picks.
MATCH (b:Building)
WHERE b.role = 'Shelter'
  AND point.withinBBox(b.location, point({longitude: $minx, latitude: $miny}), point({longitude: $maxx, latitude: $maxy}))
RETURN b.id AS id

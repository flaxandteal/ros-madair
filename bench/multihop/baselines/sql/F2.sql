-- F2 (plain SQL): buildings in the bbox (any role) -> keyholder -> member_of; distinct organisations
SELECT DISTINCT m.tgt AS id
FROM n_Building b JOIN e_keyholder k ON k.src = b.id JOIN e_member_of m ON m.src = k.tgt
WHERE b.lng >= {minx} AND b.lng <= {maxx} AND b.lat >= {miny} AND b.lat <= {maxy}

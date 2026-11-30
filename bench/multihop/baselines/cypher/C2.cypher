// C2: every resource linking to the seed Building, any predicate
MATCH (s:Building {id: $seed})<--(r)
RETURN DISTINCT r.id AS id

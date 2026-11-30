// Q5: Organisation seed -> parent transitively to the root (<= 8); returns the root
// (the ancestor with no outgoing parent), as WP0.1's IR does
MATCH (s:Organisation {id: $seed})-[:parent*1..8]->(r:Organisation)
WHERE NOT (r)-[:parent]->()
RETURN DISTINCT r.id AS id

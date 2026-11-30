// Q2: Lemma seed -> derived_from chain to its root (<= 10); returns the root
// (the ancestor with no outgoing derived_from), as WP0.1's IR does
MATCH (s:Lemma {id: $seed})-[:derived_from*1..10]->(r:Lemma)
WHERE NOT (r)-[:derived_from]->()
RETURN DISTINCT r.id AS id

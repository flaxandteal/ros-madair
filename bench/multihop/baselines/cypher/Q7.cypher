// Q7: Building seed <- lives_at (Persons living there) -> carer -> lives_at; distinct Buildings.
// Split MATCH so relationship-uniqueness cannot drop the case carer = resident (self-carer).
MATCH (s:Building {id: $seed})<-[:lives_at]-(:Person)-[:carer]->(c:Person)
MATCH (c)-[:lives_at]->(b:Building)
RETURN DISTINCT b.id AS id

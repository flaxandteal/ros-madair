// Q4: Building seed -> keyholder -> member_of -> holds_keys_for; distinct other Buildings
MATCH (s:Building {id: $seed})-[:keyholder]->(:Person)-[:member_of]->(:Organisation)-[:holds_keys_for]->(b:Building)
WHERE b <> s
RETURN DISTINCT b.id AS id

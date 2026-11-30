// F1: Organisation seed <- member_of (its members) -> lives_at -> keyholder; distinct Persons (the keyholders)
MATCH (o:Organisation {id: $seed})<-[:member_of]-(:Person)-[:lives_at]->(:Building)-[:keyholder]->(k:Person)
RETURN DISTINCT k.id AS id

// Q3: Lemma seed -> sense -> gloss -> example -> contributor; distinct Persons
MATCH (s:Lemma {id: $seed})-[:sense]->(:Sense)-[:gloss]->(:Sense)-[:example]->(:Example)-[:contributor]->(p:Person)
RETURN DISTINCT p.id AS id

// Q6: Building seed -> insured_by -> insurer; Policies with that insurer -> covers, role = Shelter.
// Two MATCH clauses on purpose: Cypher relationship-uniqueness inside one MATCH would forbid
// re-using the seed policy's own :insurer edge, dropping the seed policy from "Policies with
// that insurer" (SPEC includes it).
MATCH (s:Building {id: $seed})-[:insured_by]->(:Policy)-[:insurer]->(o:Organisation)
MATCH (o)<-[:insurer]-(:Policy)-[:covers]->(b:Building)
WHERE b.role = 'Shelter'
RETURN DISTINCT b.id AS id

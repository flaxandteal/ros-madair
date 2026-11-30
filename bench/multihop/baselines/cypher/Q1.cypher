// Q1: Lemma seed -> see_also transitively, depth 1..4, distinct lemmas (seed excluded)
MATCH (s:Lemma {id: $seed})-[:see_also*1..4]->(l:Lemma)
WHERE l <> s
RETURN DISTINCT l.id AS id

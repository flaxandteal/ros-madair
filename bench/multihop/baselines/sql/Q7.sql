SELECT DISTINCT c.tgt AS id
FROM e_lives_at a JOIN e_carer b ON b.src = a.src JOIN e_lives_at c ON c.src = b.tgt
WHERE a.tgt = '{seed}'

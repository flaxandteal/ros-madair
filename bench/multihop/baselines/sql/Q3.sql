SELECT DISTINCT d.tgt AS id
FROM e_sense a JOIN e_gloss b ON b.src = a.tgt JOIN e_example c ON c.src = b.tgt JOIN e_contributor d ON d.src = c.tgt
WHERE a.src = '{seed}'

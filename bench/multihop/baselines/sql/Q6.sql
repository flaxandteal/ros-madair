SELECT DISTINCT d.tgt AS id
FROM e_insured_by a JOIN e_insurer b ON b.src = a.tgt JOIN e_insurer c ON c.tgt = b.tgt
     JOIN e_covers d ON d.src = c.src JOIN n_Building t ON t.id = d.tgt
WHERE a.src = '{seed}' AND t.role = 'Shelter'

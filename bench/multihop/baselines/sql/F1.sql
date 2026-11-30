-- F1 (plain SQL): members of the seed organisation -> lives_at -> keyholder; distinct keyholders
SELECT DISTINCT c.tgt AS id
FROM e_member_of a JOIN e_lives_at b ON b.src = a.src JOIN e_keyholder c ON c.src = b.tgt
WHERE a.tgt = '{seed}'

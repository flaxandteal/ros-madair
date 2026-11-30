SELECT DISTINCT c.tgt AS id
FROM e_keyholder a JOIN e_member_of b ON b.src = a.tgt JOIN e_holds_keys_for c ON c.src = b.tgt
WHERE a.src = '{seed}' AND c.tgt <> '{seed}'

SELECT b.tgt AS id, count(DISTINCT a.tgt) AS n
FROM e_keyholder a JOIN e_member_of b ON b.src = a.tgt
GROUP BY b.tgt

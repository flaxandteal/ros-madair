SELECT src AS id FROM e_lives_at WHERE tgt = '{seed}'
UNION SELECT src FROM e_holds_keys_for WHERE tgt = '{seed}'
UNION SELECT src FROM e_covers WHERE tgt = '{seed}'

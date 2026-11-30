-- C2: compiled by ros_madair_compile::compile_query (seed Some("01000000-0000-4000-8000-00000001216d"))
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '01000000-0000-4000-8000-00000001216d'

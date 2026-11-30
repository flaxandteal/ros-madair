-- C3: compiled by ros_madair_compile::compile_query (seed None)
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '02b00002-0000-4000-8000-000000000000' AND src_nodegroup = '02c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '01b00003-0000-4000-8000-000000000000' AND src_nodegroup = '01c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT resource_id FROM tiles))

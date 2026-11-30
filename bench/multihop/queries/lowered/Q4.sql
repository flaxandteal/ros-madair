-- Q4: compiled by ros_madair_compile::compile_query (seed Some("01000000-0000-4000-8000-000000006767"))
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
WITH _rm1 AS MATERIALIZED (SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF')
(SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '03b00002-0000-4000-8000-000000000000' AND src_nodegroup = '03c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '02b00002-0000-4000-8000-000000000000' AND src_nodegroup = '02c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '01b00003-0000-4000-8000-000000000000' AND src_nodegroup = '01c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm1))))
INTERSECT
(SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '01c00000-0000-4000-8000-000000000000' EXCEPT (SELECT resource_id FROM _rm1))

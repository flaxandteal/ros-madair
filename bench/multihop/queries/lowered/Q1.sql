-- Q1: compiled by ros_madair_compile::compile_query (seed Some("05000000-0000-4000-8000-000000003d52"))
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
WITH _rm1 AS MATERIALIZED (SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF'),
_rm2 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00003-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm1)),
_rm3 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00003-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm2)),
_rm4 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00003-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm3))
((SELECT resource_id FROM _rm2)
UNION
(SELECT resource_id FROM _rm3)
UNION
(SELECT resource_id FROM _rm4)
UNION
(SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00003-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm4)))
INTERSECT
(SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '05c00000-0000-4000-8000-000000000000' EXCEPT (SELECT resource_id FROM _rm1))

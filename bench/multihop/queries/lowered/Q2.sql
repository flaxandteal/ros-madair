-- Q2: compiled by ros_madair_compile::compile_query (seed Some("05000000-0000-4000-8000-000000007ac7"))
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
WITH _rm1 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF')),
_rm2 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm1)),
_rm3 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm2)),
_rm4 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm3)),
_rm5 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm4)),
_rm6 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm5)),
_rm7 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm6)),
_rm8 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm7)),
_rm9 AS MATERIALIZED (SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm8))
((SELECT resource_id FROM _rm1)
UNION
(SELECT resource_id FROM _rm2)
UNION
(SELECT resource_id FROM _rm3)
UNION
(SELECT resource_id FROM _rm4)
UNION
(SELECT resource_id FROM _rm5)
UNION
(SELECT resource_id FROM _rm6)
UNION
(SELECT resource_id FROM _rm7)
UNION
(SELECT resource_id FROM _rm8)
UNION
(SELECT resource_id FROM _rm9)
UNION
(SELECT DISTINCT target_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000' AND src_nodegroup = '05c00000-0000-4000-8000-000000000000' AND src_resource IN (SELECT resource_id FROM _rm9)))
INTERSECT
(SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '05c00000-0000-4000-8000-000000000000' EXCEPT (SELECT DISTINCT src_resource AS resource_id FROM edges WHERE src_node = '05b00004-0000-4000-8000-000000000000'))

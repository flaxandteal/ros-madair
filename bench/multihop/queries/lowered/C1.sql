-- C1: compiled by ros_madair_compile::compile_query (seed None)
-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)
(SELECT DISTINCT resource_id FROM concept_index WHERE node_id = '01b00002-0000-4000-8000-000000000000' AND concept_id = 'Shelter')
INTERSECT
(SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '01c00000-0000-4000-8000-000000000000' AND NOT (geo_min_lng > 80.28999999999999 OR geo_max_lng < 80.25 OR geo_min_lat > 13.1 OR geo_max_lat < 13.06))

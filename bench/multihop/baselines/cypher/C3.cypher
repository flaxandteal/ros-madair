// C3: count of distinct keyholders per Organisation across all Buildings (via member_of)
MATCH (:Building)-[:keyholder]->(p:Person)-[:member_of]->(o:Organisation)
RETURN o.id AS id, count(DISTINCT p) AS n

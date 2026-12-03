CREATE TEMP TABLE bench_discovery_enrs AS
  SELECT enr FROM node_record WHERE ip4 << '127.76.0.0/14';
DELETE FROM node_record_execution WHERE enr IN (SELECT enr FROM bench_discovery_enrs);
DELETE FROM node_record_consensus WHERE enr IN (SELECT enr FROM bench_discovery_enrs);
DELETE FROM node_record_activity WHERE enr IN (SELECT enr FROM bench_discovery_enrs);
DELETE FROM node_record WHERE enr IN (SELECT enr FROM bench_discovery_enrs);

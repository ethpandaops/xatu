-- Independent size provenance. Coordinate pending migrations032/033 before advancing to034.

ALTER TABLE libp2p_gossipsub_beacon_block_local ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

ALTER TABLE libp2p_gossipsub_beacon_block ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

ALTER TABLE libp2p_gossipsub_execution_payload_envelope_local ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

ALTER TABLE libp2p_gossipsub_execution_payload_envelope ON CLUSTER '{cluster}'
  ADD COLUMN IF NOT EXISTS message_size_compressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_uncompressed Nullable(UInt32),
  ADD COLUMN IF NOT EXISTS message_size_source LowCardinality(String);

-- Removes provenance only; legacy message_size is unchanged.

ALTER TABLE libp2p_gossipsub_beacon_block_local ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

ALTER TABLE libp2p_gossipsub_beacon_block ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

ALTER TABLE libp2p_gossipsub_aggregate_and_proof_local ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

ALTER TABLE libp2p_gossipsub_aggregate_and_proof ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

ALTER TABLE libp2p_gossipsub_execution_payload_envelope_local ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

ALTER TABLE libp2p_gossipsub_execution_payload_envelope ON CLUSTER '{cluster}'
  DROP COLUMN IF EXISTS message_size_compressed,
  DROP COLUMN IF EXISTS message_size_uncompressed,
  DROP COLUMN IF EXISTS message_size_source;

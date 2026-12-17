-- No semicolon may appear in this file except at the end of a statement, in a
-- comment or inside a COMMENT string: the migration runner splits statements on
-- every one.

ALTER TABLE libp2p_gossipsub_attester_slashing_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_attester_slashing ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_proposer_slashing_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_proposer_slashing ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_voluntary_exit_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_voluntary_exit ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_bls_to_execution_change_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, with the validation outcome the receiving client reached.';

ALTER TABLE libp2p_gossipsub_bls_to_execution_change ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `outcome` LowCardinality(String) COMMENT 'Gossip validation outcome the receiving client reached: ACCEPT, IGNORE or REJECT. Empty on rows written before clients reported it' AFTER topic_encoding,
    MODIFY COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, with the validation outcome the receiving client reached.';

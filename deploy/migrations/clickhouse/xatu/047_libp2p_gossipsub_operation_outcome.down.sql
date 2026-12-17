ALTER TABLE libp2p_gossipsub_attester_slashing ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_attester_slashing_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_proposer_slashing ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_proposer_slashing_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_voluntary_exit ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_voluntary_exit_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_bls_to_execution_change ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, before gossip validation.';

ALTER TABLE libp2p_gossipsub_bls_to_execution_change_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS outcome,
    MODIFY COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, before gossip validation.';

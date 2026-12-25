-- mev_relay_validator_registration: the signature each relay returns with a
-- registration.
--
-- No semicolon may appear in this file except at the end of a statement, in a
-- comment or inside a COMMENT string: the migration runner splits statements on
-- every one.
ALTER TABLE mev_relay_validator_registration_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `signature` String COMMENT 'Signature over the validator registration made with the validator key. Empty on rows written before the relay monitor recorded it' CODEC(ZSTD(1)) AFTER fee_recipient;

ALTER TABLE mev_relay_validator_registration ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `signature` String COMMENT 'Signature over the validator registration made with the validator key. Empty on rows written before the relay monitor recorded it' CODEC(ZSTD(1)) AFTER fee_recipient;

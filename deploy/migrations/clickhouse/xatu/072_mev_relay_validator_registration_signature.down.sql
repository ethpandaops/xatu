ALTER TABLE mev_relay_validator_registration ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `signature`;

ALTER TABLE mev_relay_validator_registration_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS `signature`;

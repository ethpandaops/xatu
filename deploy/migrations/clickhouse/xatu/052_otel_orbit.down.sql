DROP TABLE IF EXISTS otel_orbit_block_verification ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_orbit_block_verification_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_orbit_proposal_attempt ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_orbit_proposal_attempt_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_orbit_duty_completed ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_orbit_duty_completed_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_orbit_duty_scheduled ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_orbit_duty_scheduled_local ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS otel_orbit_context ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS otel_orbit_context_local ON CLUSTER '{cluster}' SYNC;

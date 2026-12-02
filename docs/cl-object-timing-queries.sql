-- Bind network:String, start_ns:Int64, end_ns:Int64, context_start_ns:Int64.
-- Source UTC partition bounds must be explicit; contexts may precede samples.
-- These diagnostics do not certify clock quality or causal origin attribution.

-- Record availability per family table.
SELECT event_name, count() AS stored_rows, uniqExact(process_id) AS processes
FROM
(
    SELECT 'eth.cl.context' AS event_name, process_id FROM otel_cl_context
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT 'eth.cl.object_published', process_id FROM otel_cl_object_published
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT 'eth.cl.object_received', process_id FROM otel_cl_object_received
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT 'eth.cl.object_stage', process_id FROM otel_cl_object_stage
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT 'eth.cl.object_processed', process_id FROM otel_cl_object_processed
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
)
GROUP BY event_name;

-- Missing references remain in the denominator. Exact repeated context data is
-- harmless; this diagnostic counts identity existence only. Run the checker to
-- reject mutable/conflicting context and message contents before analysis.
WITH contexts AS
(
    SELECT DISTINCT process_id, context_id FROM otel_cl_context
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
), receipts AS
(
    SELECT DISTINCT process_id, receipt_id FROM otel_cl_object_received
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
), attempts AS
(
    SELECT DISTINCT process_id, context_id, receipt_id, canonical_record_json
    FROM otel_cl_object_processed
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
)
SELECT count() AS attempts,
       countIf(isNull(c.context_id)) AS unresolved_contexts,
       countIf(isNull(r.receipt_id)) AS unresolved_receipts
FROM attempts p
LEFT JOIN contexts c ON p.process_id = c.process_id AND p.context_id = c.context_id
LEFT JOIN receipts r ON p.process_id = r.process_id AND p.receipt_id = r.receipt_id
SETTINGS join_use_nulls = 1;

-- Export a bounded immutable-window record array for the offline checker.
-- Do not group by whole row and discard conflicting event-sequence keys.
SELECT concat('[', arrayStringConcat(groupArray(canonical_record_json), ','), ']') AS records
FROM
(
    SELECT canonical_record_json FROM otel_cl_context
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT canonical_record_json FROM otel_cl_object_published
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT canonical_record_json FROM otel_cl_object_received
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT canonical_record_json FROM otel_cl_object_stage
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
    UNION ALL
    SELECT canonical_record_json FROM otel_cl_object_processed
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
)
SETTINGS max_result_bytes = 67108864, max_rows_to_group_by = 100000,
         max_memory_usage = 268435456;

-- Native-stage coverage: references are optional; separate known-unresolved from
-- explicitly unavailable. A result may follow a closed attempt by many slots.
-- Join window should include earlier receipts/attempts, not only stage time.
-- This is an existence diagnostic, NOT a claim of causal/object compatibility;
-- run reconciliation first for latency analysis. No fabricated parent matching.
WITH contexts AS
(
    SELECT DISTINCT process_id, context_id FROM otel_cl_context
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
), attempts AS
(
    SELECT DISTINCT process_id, attempt_id FROM otel_cl_object_processed
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({context_start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
), stages AS
(
    SELECT DISTINCT process_id, context_id, stage_id, stage, outcome,
        related_attempt_id, related_attempt_missing, canonical_record_json
    FROM otel_cl_object_stage
    WHERE meta_network_name = {network:String}
      AND event_date_time >= fromUnixTimestamp64Nano({start_ns:Int64})
      AND event_date_time < fromUnixTimestamp64Nano({end_ns:Int64})
)
SELECT stage, outcome, count() AS observations,
       countIf(isNull(c.context_id)) AS unresolved_contexts,
       countIf(isNull(s.related_attempt_id)) AS unavailable_attempt_refs,
       countIf(isNotNull(s.related_attempt_id) AND isNull(p.attempt_id)) AS unresolved_attempts
FROM stages s
LEFT JOIN contexts c ON s.process_id=c.process_id AND s.context_id=c.context_id
LEFT JOIN attempts p ON s.process_id=p.process_id AND s.related_attempt_id=p.attempt_id
GROUP BY stage, outcome
SETTINGS join_use_nulls=1;

package pq_test

import (
	"encoding/json"
	"strconv"
	"strings"
	"testing"

	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/pq"
)

const (
	processIDKey     = "process_id"
	missingField     = "missing"
	processedEvent   = "pq.aggregate_processed"
	publicationEvent = "pq.aggregate_publication"
	outcomeKey       = "outcome"
	atKey            = "at"
	topicKey         = "topic"
	acceptedValue    = "accepted"
	unknownValue     = "unknown"
	rejectedValue    = "rejected"
	notExposedValue  = "not_exposed"
	reasonKey        = "reason"
	verifyScopeKey   = "proof_verify_scope"
)

type row map[string]any

func normalizeSnapshot(t *testing.T, snapshot map[string]any) row {
	t.Helper()

	r := row{}

	for col, v := range snapshot {
		switch v := v.(type) {
		case int64:
			require.True(t, strings.HasSuffix(col, "date_time"), "unexpected int64 column %s", col)
			r[col] = strconv.FormatInt(v, 10)
		case []string:
			values := make([]any, len(v))
			for i, s := range v {
				values[i] = s
			}

			r[col] = values
		case []uint64:
			values := make([]any, len(v))
			for i, n := range v {
				values[i] = n
			}

			r[col] = values
		default:
			r[col] = v
		}
	}

	return r
}

func (r row) str(col string) string {
	s, _ := r[col].(string)

	return s
}

func (r row) num(col string) (json.Number, bool) {
	n, ok := r[col].(uint64)

	return json.Number(strconv.FormatUint(n, 10)), ok
}

func (r row) decimal(col string) (string, bool) {
	if s, ok := r[col].(string); ok {
		return s, true
	}

	n, ok := r[col].(uint64)

	return strconv.FormatUint(n, 10), ok
}

func (r row) list(col string) []any {
	l, _ := r[col].([]any)

	return l
}

type object map[string]any

func (o object) str(key string, r row, col string) {
	if s := r.str(col); s != "" {
		o[key] = s
	}
}

func (o object) num(key string, r row, col string) {
	if n, ok := r.num(col); ok {
		o[key] = n
	}
}

func (o object) decimal(key string, r row, col string) {
	if s, ok := r.decimal(col); ok {
		o[key] = s
	}
}

func (o object) set(key string, v map[string]any) {
	if v != nil {
		o[key] = v
	}
}

func timeAt(r row, prefix string) map[string]any {
	unixNs, ok := r.decimal(prefix + "_date_time")
	if !ok {
		return nil
	}

	monoNs, _ := r.decimal(prefix + "_mono_ns")

	return map[string]any{processIDKey: r.str(prefix + "_process_id"), "unix_ns": unixNs, "mono_ns": monoNs}
}

func pointAt(r row, prefix string) map[string]any {
	if missing := r.str(prefix + "_missing"); missing != "" {
		return map[string]any{missingField: missing}
	}

	return timeAt(r, prefix)
}

func refAt(r row, prefix string) map[string]any {
	if r.str(prefix+"_id") == "" {
		return nil
	}

	return map[string]any{processIDKey: r.str(prefix + "_process_id"), "id": r.str(prefix + "_id")}
}

func refsAt(r row, prefix string) []any {
	processes, ids := r.list(prefix+"_process_id"), r.list(prefix+"_id")
	refs := make([]any, len(ids))

	for i := range ids {
		refs[i] = map[string]any{processIDKey: processes[i], "id": ids[i]}
	}

	return refs
}

func numOrMissing(r row, col string, missingCol string) any {
	if n, ok := r.num(col); ok {
		return n
	}

	reason := notExposedValue
	if missingCol != "" {
		reason = r.str(missingCol)
	}

	return map[string]any{missingField: reason}
}

func rootOrMissing(r row, col string) any {
	if s, ok := r[col].(string); ok {
		return s
	}

	return map[string]any{missingField: notExposedValue}
}

func metadataAt(r row, o object) {
	o.str("metadata_status", r, "metadata_status")

	if r.str("metadata_status") != "decoded" {
		return
	}

	bits := object{}

	switch missing := r.str("vote_aggregation_bits_missing"); missing {
	case "":
		bits.num("bit_length", r, "vote_aggregation_bits_bit_length")
		bits["ssz"] = r.str("vote_aggregation_bits_ssz")
	case "limit_exceeded":
		bits.num("bit_length", r, "vote_aggregation_bits_bit_length")
		bits[missingField] = missing
	default:
		bits[missingField] = missing
	}

	committee := object{}
	if missing := r.str("vote_committee_missing"); missing != "" {
		committee[missingField] = missing
	} else {
		committee.num("members", r, "vote_committee_members")
		committee["state_root"] = rootOrMissing(r, "vote_committee_state_root")
	}

	o["vote"] = map[string]any{
		"slot":                  numOrMissing(r, "vote_slot", ""),
		"committee_index":       numOrMissing(r, "vote_committee_index", "vote_committee_index_missing"),
		"attestation_data_root": rootOrMissing(r, "vote_attestation_data_root"),
		"signers":               numOrMissing(r, "vote_signers", ""),
		"aggregation_bits":      map[string]any(bits),
		"committee":             map[string]any(committee),
	}
	o["sizes"] = map[string]any{
		"ssz_bytes":                numOrMissing(r, "sizes_ssz_bytes", ""),
		"compressed_payload_bytes": numOrMissing(r, "sizes_compressed_payload_bytes", ""),
		"proof_bytes":              numOrMissing(r, "sizes_proof_bytes", ""),
	}
}

func workloadAt(t *testing.T, r row) map[string]any {
	t.Helper()

	w := object{}
	w.str("kind", r, "workload_kind")
	w.str("purpose", r, "workload_purpose")

	for _, key := range append(committeeKeys, "signatures", "proposal_slot", "vote_slot", "input_proofs", "input_messages", "raw_signatures", "attempt_index", "plan_call_index") {
		w.num(key, r, "workload_"+key)
	}

	for _, key := range []string{"sequence", "baseline", "plan", "previous_retained_result"} {
		w.set(key, refAt(r, "workload_"+key))
	}

	if r["workload_vote_slots_present"] == true {
		slots := make([]any, 0, len(r.list("workload_vote_slots")))
		for _, s := range r.list("workload_vote_slots") {
			slots = append(slots, uintNumber(t, s))
		}

		w["vote_slots"] = slots
	}

	return w
}

func submissionAt(r row, o object) {
	if r.str("submission_concurrency_pool") == "" {
		return
	}

	s := object{"sampled": timeAt(r, "submission_concurrency_sampled"), "pool": r.str("submission_concurrency_pool")}
	s.num("active_jobs_excluding_self", r, "submission_concurrency_active_jobs_excluding_self")
	s.num("queued_jobs_excluding_self", r, "submission_concurrency_queued_jobs_excluding_self")
	o["submission_concurrency"] = map[string]any(s)
}

func rowToRecord(t *testing.T, eventName string, r row) map[string]any {
	t.Helper()

	build, ok := dataFromRow[eventName]
	require.True(t, ok, "no row mapping for %s", eventName)

	seq, _ := r.num("event_seq")
	ts, _ := r.decimal("event_date_time")
	d := object{}
	build(t, r, d)

	return map[string]any{
		"schema_version":    r.str("schema_version"),
		"event_name":        eventName,
		"node_id":           r.str("node_id"),
		"service_name":      r.str("service_name"),
		processIDKey:        r.str(processIDKey),
		"event_seq":         seq,
		"context_id":        r.str("context_id"),
		"timestamp_unix_ns": ts,
		"mode":              r.str("mode"),
		"data":              map[string]any(d),
	}
}

var dataFromRow = map[string]func(t *testing.T, r row, d object){
	"pq.context": contextFromRow,
	"pq.aggregate_received": func(_ *testing.T, r row, d object) {
		messageFromRow(r, d, false)
		d.set("attempt", refAt(r, "attempt"))
		d.set("received", timeAt(r, "received"))
	},
	processedEvent: func(t *testing.T, r row, d object) {
		t.Helper()

		if r.str("schema_version") == pq.SchemaVersion05 {
			processed05FromRow(t, r, d)

			return
		}

		messageFromRow(r, d, false)
		d.set("attempt", refAt(r, "attempt"))
		d.set("receipt_attempt", refAt(r, "receipt_attempt"))
		metadataAt(r, d)

		for _, key := range append(validationPoints, "usable") {
			d.set(key, pointAt(r, key))
		}

		for _, key := range []string{"validation_outcome", "pool_outcome", reasonKey, "terminal_stage", verifyScopeKey} {
			d.str(key, r, key)
		}

		d.set("batch", refAt(r, "batch"))
		d.decimal("proof_verify_ns", r, "proof_verify_ns")
	},
	"pq.aggregate_published": func(_ *testing.T, r row, d object) {
		messageFromRow(r, d, true)
		d.set("publication", refAt(r, "publication"))
		d.set("requested", timeAt(r, "requested"))
		d.set("returned", pointAt(r, "returned"))
		d.str(outcomeKey, r, outcomeKey)
		d.str(reasonKey, r, reasonKey)
		d.set("operation", refAt(r, "operation"))
		d.set("duty", refAt(r, "duty"))
		d.num("duty_revision", r, "duty_revision")
		metadataAt(r, d)
		d.set("handoff", pointAt(r, "handoff"))
		d.num("recipient_count", r, "recipient_count")
	},
	publicationEvent: func(_ *testing.T, r row, d object) {
		messageFromRow(r, d, true)
		d.set("publication", refAt(r, "publication"))
		d.set("invoked", pointAt(r, "invoked"))
		d.set("operation", refAt(r, "operation"))
		d.set("duty", refAt(r, "duty"))
		d.num("duty_revision", r, "duty_revision")
		metadataAt(r, d)
		d.set("handoff", pointAt(r, "handoff"))
		d.num("recipient_count", r, "recipient_count")

		result := object{outcomeKey: r.str("result_outcome")}
		if r.str("result_stage") != "" {
			result["stage"] = r.str("result_stage")
			result[atKey] = pointAt(r, "result")
			result.str(reasonKey, r, "result_reason")
		}

		d["result"] = map[string]any(result)
		d["closed"] = closedAt(r)
	},
	"pq.validation_batch": func(_ *testing.T, r row, d object) {
		d.set("batch", refAt(r, "batch"))

		for _, key := range validationPoints {
			d.set(key, pointAt(r, key))
		}

		d["members"] = refsAt(r, "members")
		d.num("member_count", r, "member_count")
		d.str(outcomeKey, r, outcomeKey)
		d.decimal("proof_verify_ns", r, "proof_verify_ns")
		d.str(verifyScopeKey, r, verifyScopeKey)
	},
	"pq.operation_admitted":  operationAdmittedFromRow,
	"pq.operation_completed": operationCompletedFromRow,
	"pq.duty_scheduled": func(_ *testing.T, r row, d object) {
		d.set("duty", refAt(r, "duty"))
		d.num("revision", r, "revision")
		d.str("kind", r, "kind")
		d.num("slot", r, "slot")
		d.set("known", timeAt(r, "known"))
		d.decimal("collection_unix_ns", r, "collection_date_time")
		d.decimal("broadcast_unix_ns", r, "broadcast_date_time")
		d.decimal("proposal_unix_ns", r, "proposal_date_time")
		d.decimal("scheduled_publish_unix_ns", r, "scheduled_publish_date_time")

		for _, key := range append(committeeKeys, "aggregator_position") {
			d.num(key, r, key)
		}
	},
	"pq.duty_completed":    dutyCompletedFromRow,
	"pq.aggregate_traffic": trafficFromRow,
}

var (
	validationPoints = []string{"queued", "started", "finished"}
	committeeKeys    = []string{"committee_index", "committee_members", "committees_per_slot"}
	directions       = []string{"rx", "tx"}
)

func processed05FromRow(_ *testing.T, r row, d object) {
	messageFromRow(r, d, false)
	d.set("attempt", refAt(r, "attempt"))

	if missing := r.str("receipt_attempt_missing"); missing != "" {
		d["receipt_attempt"] = map[string]any{missingField: missing}
	} else {
		d.set("receipt_attempt", refAt(r, "receipt_attempt"))
	}

	metadataAt(r, d)

	for _, key := range []string{"submitted", "started", "finished", "usable"} {
		d.set(key, pointAt(r, key))
	}

	admission := object{outcomeKey: r.str("admission_outcome")}
	if o := r.str("admission_outcome"); o == acceptedValue || o == rejectedValue {
		admission[atKey] = pointAt(r, "admission")
		admission.str(reasonKey, r, "admission_reason")
	}

	d["admission"] = map[string]any(admission)

	for _, key := range []string{outcomeKey, "decision_stage", "pool_outcome", reasonKey, "pool_reason", verifyScopeKey} {
		d.str(key, r, key)
	}

	d.set("batch", refAt(r, "batch"))
	d.decimal("proof_verify_ns", r, "proof_verify_ns")
	d["closed"] = closedAt(r)
}

func closedAt(r row) map[string]any {
	return map[string]any{atKey: timeAt(r, "closed"), "cause": r.str("closed_cause")}
}

func messageFromRow(r row, d object, gossipIDOptional bool) {
	m := map[string]any{topicKey: r.str("message_topic")}
	if id, ok := r["message_gossip_id"].(string); ok && (id != "" || !gossipIDOptional) {
		m["gossip_id"] = id
	} else {
		m[missingField] = "not_created"
	}

	d["message"] = m
}

func contextFromRow(t *testing.T, r row, d object) {
	t.Helper()

	d.str("network", r, "network")
	d.str("genesis_root", r, "genesis_root")
	d.decimal("genesis_unix_ns", r, "genesis_date_time")
	d.decimal("slot_ns", r, "slot_ns")
	d.str("client_commit", r, "client_commit")
	d.str("prover_revision", r, "prover_revision")

	if params, ok := r["proof_parameters"].(string); ok {
		var v map[string]any

		decoder := json.NewDecoder(strings.NewReader(params))
		decoder.UseNumber()
		require.NoError(t, decoder.Decode(&v))

		d["proof_parameters"] = v
	}

	for _, key := range []string{"hardware_ref", "metrics_node_ref", "schedule_ref", "gossip_id_algorithm", "instrumentation_revision"} {
		d.str(key, r, key)
	}

	d.num("effective_prover_threads", r, "effective_prover_threads")

	hooks := object{"receipt": map[string]any{
		"code_location": r.str("hooks_receipt_code_location"),
		"decompression": r.str("hooks_receipt_decompression"),
		"deduplication": r.str("hooks_receipt_deduplication"),
	}}
	for _, key := range []string{"validation_start", "validation_finish", "usable", "publish", "backend_start", "backend_finish", "backend_scope", "caller_scope", verifyScopeKey, "validation_batching", "validation_batch"} {
		hooks[key] = r.str("hooks_" + key)
	}

	d["hooks"] = map[string]any(hooks)
	d["unavailable"] = r.list("unavailable")
}

func operationAdmittedFromRow(t *testing.T, r row, d object) {
	t.Helper()

	d.set("operation", refAt(r, "operation"))
	d.set("duty", refAt(r, "duty"))
	d.num("duty_revision", r, "duty_revision")
	d["workload"] = workloadAt(t, r)
	d.set("queued", timeAt(r, "queued"))
	submissionAt(r, d)
}

func operationCompletedFromRow(t *testing.T, r row, d object) {
	t.Helper()
	operationAdmittedFromRow(t, r, d)

	for _, key := range []string{"started", "backend_finished", "ready", "rpc_started", "rpc_finished", "caller_started", "caller_finished", "worker_started", "plan_ready"} {
		d.set(key, pointAt(r, key))
	}

	d.set("terminal", timeAt(r, "terminal"))

	for _, key := range []string{"timing_scope", outcomeKey, reasonKey, "ready_kind"} {
		d.str(key, r, key)
	}

	d.num("output_proof_bytes", r, "output_proof_bytes")

	if r["claims_present"] == true {
		claims := object{}
		for _, key := range []string{"input_sum", "input_unique", "baseline_unique", "output_unique", "added_unique"} {
			claims.num(key, r, "claims_"+key)
		}

		d["claims"] = map[string]any(claims)
	}

	if r.str("credited_definition") != "" {
		credited := object{}
		for _, key := range []string{"parent_root", "state_root", "definition", "unit"} {
			credited.str(key, r, "credited_"+key)
		}

		credited.num("baseline", r, "credited_baseline")
		credited.num("output", r, "credited_output")
		d["credited"] = map[string]any(credited)
	}

	if r.str("concurrency_pool") != "" {
		concurrency := object{"pool": r.str("concurrency_pool")}
		concurrency.num("active_jobs_including_self", r, "concurrency_active_jobs_including_self")
		concurrency.num("queued_jobs_excluding_self", r, "concurrency_queued_jobs_excluding_self")
		d["concurrency"] = map[string]any(concurrency)
	}
}

func uintNumber(t *testing.T, v any) json.Number {
	t.Helper()

	n, ok := v.(uint64)
	require.True(t, ok, "want uint64, got %T", v)

	return json.Number(strconv.FormatUint(n, 10))
}

func dutyCompletedFromRow(t *testing.T, r row, d object) {
	t.Helper()

	d.set("duty", refAt(r, "duty"))
	d.num("revision", r, "revision")
	d.str("kind", r, "kind")
	d.num("slot", r, "slot")
	d.set("terminal", timeAt(r, "terminal"))
	d.str(outcomeKey, r, outcomeKey)
	d.str(reasonKey, r, reasonKey)

	if r["late"] != nil {
		d["late"] = r["late"]
	}

	d.decimal("deadline_unix_ns", r, "deadline_date_time")

	for _, key := range []string{"collection_closed", "selection_time", "published_at"} {
		d.set(key, pointAt(r, key))
	}

	d.num("available_signers", r, "available_signers")
	d.num("selected_signers", r, "selected_signers")
	d.str("parent_root", r, "parent_root")
	d.set("publication", refAt(r, "publication"))
	d.num("attestation_records", r, "attestation_records")

	if r["selected_operations_present"] == true {
		d["selected_operations"] = refsAt(r, "selected_operations")
	}

	if r["reused_messages_present"] == true {
		topics, ids := r.list("reused_messages_topic"), r.list("reused_messages_gossip_id")
		messages := make([]any, len(topics))

		for i := range topics {
			messages[i] = map[string]any{topicKey: topics[i], "gossip_id": ids[i]}
		}

		d["reused_messages"] = messages
	}

	if r["claims_by_slot_present"] == true {
		slots, claims := r.list("claims_by_slot_slot"), r.list("claims_by_slot_claims")
		groups := make([]any, len(slots))

		for i := range slots {
			groups[i] = map[string]any{"slot": uintNumber(t, slots[i]), "claims": uintNumber(t, claims[i])}
		}

		d["claims_by_slot"] = groups
	}
}

func trafficFromRow(t *testing.T, r row, d object) {
	t.Helper()

	d.str(topicKey, r, topicKey)
	d.set("window_start", timeAt(r, "window_start"))
	d.decimal("bucket_ns", r, "bucket_ns")

	buckets := make([]any, len(r.list("buckets_rx_missing")))
	for i := range buckets {
		buckets[i] = map[string]any{}
	}

	for _, dir := range directions {
		d[dir+"_scope"] = map[string]any{
			"code_location":    r.str(dir + "_scope_code_location"),
			"payload_encoding": r.str(dir + "_scope_payload_encoding"),
			"copy_basis":       r.str(dir + "_scope_copy_basis"),
		}

		for i, m := range r.list("buckets_" + dir + "_missing") {
			bucket, _ := buckets[i].(map[string]any)

			if m != "" {
				bucket[dir] = map[string]any{missingField: m}

				continue
			}

			bucket[dir] = map[string]any{
				"payload_bytes":  uintNumber(t, r.list("buckets_" + dir + "_payload_bytes")[i]),
				"message_copies": uintNumber(t, r.list("buckets_" + dir + "_message_copies")[i]),
			}
		}
	}

	d["buckets"] = buckets
}

func canonicalJSON(t *testing.T, v any) string {
	t.Helper()

	out, err := json.MarshalIndent(v, "", "  ")
	require.NoError(t, err)

	return string(out)
}

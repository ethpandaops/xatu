package pq

import (
	"strconv"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const trafficBuckets = 10

func contextEvent(o *otlp.Object, r *otlp.Record) *pq.Context {
	c := &pq.Context{
		Envelope:                r.Envelope,
		Network:                 o.String("network", true),
		GenesisRoot:             o.Match("genesis_root", true, rootPattern),
		GenesisUnixNs:           o.UnixNano("genesis_unix_ns", true),
		SlotNs:                  o.Decimal("slot_ns", true),
		ClientCommit:            o.String("client_commit", true),
		ProverRevision:          o.String("prover_revision", false),
		ProofParameters:         jsonObject(o, "proof_parameters"),
		HardwareRef:             o.String("hardware_ref", true),
		MetricsNodeRef:          o.String("metrics_node_ref", true),
		EffectiveProverThreads:  o.UInt("effective_prover_threads", false, 1),
		ScheduleRef:             o.String("schedule_ref", true),
		GossipIdAlgorithm:       o.String("gossip_id_algorithm", true),
		InstrumentationRevision: o.String("instrumentation_revision", true),
		Hooks:                   hooks(o, "hooks"),
	}

	values, _ := o.List("unavailable", true)
	for i, v := range values {
		path := o.Path("unavailable") + "." + strconv.Itoa(i)

		switch s := o.Decoder().StringValue(path, v); s {
		case "effective_prover_threads", "prover_revision", "proof_parameters":
			c.Unavailable = append(c.Unavailable, s)
		default:
			o.Decoder().Fail(path, "%q is not a context field that can be unavailable", s)
		}
	}

	return c
}

func hooks(o *otlp.Object, key string) *pq.Hooks {
	h := o.Object(key, true)
	if h == nil {
		return nil
	}

	result := &pq.Hooks{
		ValidationStart:    h.String("validation_start", true),
		ValidationFinish:   h.String("validation_finish", true),
		Usable:             h.String("usable", true),
		Publish:            h.String("publish", true),
		BackendStart:       h.String("backend_start", true),
		BackendFinish:      h.String("backend_finish", true),
		BackendScope:       h.String("backend_scope", true),
		CallerScope:        h.String("caller_scope", true),
		ProofVerifyScope:   h.String("proof_verify_scope", true),
		ValidationBatching: h.Enum("validation_batching", true, "individual", "shared_batch", "mixed", "not_applicable", "unknown"),
		ValidationBatch:    h.String("validation_batch", true),
	}

	if receipt := h.Object("receipt", true); receipt != nil {
		order := []string{"before", "after", "unknown"}
		result.Receipt = &pq.ReceiptHook{
			CodeLocation:  receipt.String("code_location", true),
			Decompression: receipt.Enum("decompression", true, order...),
			Deduplication: receipt.Enum("deduplication", true, order...),
		}
		receipt.Done()
	}

	h.Done()

	return result
}

func aggregateProcessed(o *otlp.Object, r *otlp.Record) *pq.AggregateProcessed {
	if r.Envelope.GetSchemaVersion() == SchemaVersion05 {
		return aggregateProcessed05(o, r)
	}

	e := &pq.AggregateProcessed{
		Envelope:          r.Envelope,
		Message:           message(o, "message", false),
		Attempt:           ref(o, "attempt", true),
		ReceiptAttempt:    ref(o, "receipt_attempt", true),
		Queued:            point(o, "queued", true),
		Started:           point(o, "started", true),
		Finished:          point(o, "finished", true),
		Usable:            point(o, "usable", true),
		ValidationOutcome: o.Enum("validation_outcome", true, "accepted", "rejected", "ignored", "deferred", "error", "dropped", "expired", "cancelled"),
		PoolOutcome:       o.Enum("pool_outcome", true, "inserted", "already_available", "not_inserted", "not_applicable", "error"),
		Reason:            o.Enum("reason", true, reasons...),
		Batch:             ref(o, "batch", false),
		ProofVerifyNs:     o.Decimal("proof_verify_ns", false),
		TerminalStage:     o.Enum("terminal_stage", true, "decode", "precheck", "queue", "validation", "pool"),
		ProofVerifyScope:  o.Enum("proof_verify_scope", false, verifyScopes...),
	}
	e.MetadataStatus, e.Vote, e.Sizes = metadata(o)

	return e
}

func aggregatePublished(o *otlp.Object, r *otlp.Record) *pq.AggregatePublished {
	e := &pq.AggregatePublished{
		Envelope:       r.Envelope,
		Message:        message(o, "message", true),
		Publication:    ref(o, "publication", true),
		Requested:      timeOf(o, "requested", true),
		Returned:       point(o, "returned", true),
		Outcome:        o.Enum("outcome", true, "accepted", "failed", "unknown"),
		Reason:         o.Enum("reason", true, reasons...),
		Operation:      ref(o, "operation", false),
		Duty:           ref(o, "duty", false),
		DutyRevision:   o.UInt("duty_revision", false, 0),
		Handoff:        point(o, "handoff", false),
		RecipientCount: o.UInt("recipient_count", false, 0),
	}
	e.MetadataStatus, e.Vote, e.Sizes = metadata(o)

	return e
}

func validationBatch(o *otlp.Object, r *otlp.Record) *pq.ValidationBatch {
	e := &pq.ValidationBatch{
		Envelope:         r.Envelope,
		Batch:            ref(o, "batch", true),
		Queued:           point(o, "queued", true),
		Started:          point(o, "started", true),
		Finished:         point(o, "finished", true),
		MemberCount:      o.UInt("member_count", true, 1),
		Outcome:          o.Enum("outcome", true, "completed", "failed", "cancelled"),
		ProofVerifyNs:    o.Decimal("proof_verify_ns", false),
		ProofVerifyScope: o.Enum("proof_verify_scope", false, verifyScopes...),
	}
	e.Members, _ = refList(o, "members", true)

	return e
}

func operationCompleted(o *otlp.Object, r *otlp.Record) *pq.OperationCompleted {
	e := &pq.OperationCompleted{
		Envelope:              r.Envelope,
		Operation:             ref(o, "operation", true),
		Duty:                  ref(o, "duty", false),
		DutyRevision:          o.UInt("duty_revision", false, 0),
		Workload:              workload(o, "workload"),
		Queued:                timeOf(o, "queued", true),
		Started:               point(o, "started", true),
		BackendFinished:       point(o, "backend_finished", true),
		Ready:                 point(o, "ready", true),
		Terminal:              timeOf(o, "terminal", true),
		TimingScope:           o.Enum("timing_scope", true, "backend", "rpc", "caller"),
		RpcStarted:            point(o, "rpc_started", false),
		RpcFinished:           point(o, "rpc_finished", false),
		Outcome:               o.Enum("outcome", true, "success", "failed", "expired", "cancelled", "discarded_late"),
		Reason:                o.Enum("reason", true, reasons...),
		OutputProofBytes:      o.UInt("output_proof_bytes", false, 0),
		CallerStarted:         point(o, "caller_started", false),
		CallerFinished:        point(o, "caller_finished", false),
		WorkerStarted:         point(o, "worker_started", false),
		ReadyKind:             o.Enum("ready_kind", false, "committee", "intermediate", "proposal", "reusable"),
		PlanReady:             point(o, "plan_ready", false),
		SubmissionConcurrency: submissionConcurrency(o, "submission_concurrency"),
	}

	if c := o.Object("claims", false); c != nil {
		e.Claims = &pq.Claims{
			InputSum:       c.UInt("input_sum", false, 0),
			InputUnique:    c.UInt("input_unique", false, 0),
			BaselineUnique: c.UInt("baseline_unique", false, 0),
			OutputUnique:   c.UInt("output_unique", false, 0),
			AddedUnique:    c.UInt("added_unique", false, 0),
		}
		c.Done()
	}

	if c := o.Object("credited", false); c != nil {
		e.Credited = &pq.Credited{
			ParentRoot: c.Match("parent_root", true, rootPattern),
			StateRoot:  c.Match("state_root", true, rootPattern),
			Definition: c.String("definition", true),
			Unit:       c.String("unit", true),
			Baseline:   c.UInt("baseline", true, 0),
			Output:     c.UInt("output", true, 0),
		}
		c.Done()
	}

	if c := o.Object("concurrency", false); c != nil {
		e.Concurrency = &pq.Concurrency{
			ActiveJobsIncludingSelf: c.UInt("active_jobs_including_self", false, 0),
			QueuedJobsExcludingSelf: c.UInt("queued_jobs_excluding_self", false, 0),
			Pool:                    c.String("pool", true),
		}
		c.Done()
	}

	return e
}

func dutyScheduled(o *otlp.Object, r *otlp.Record) *pq.DutyScheduled {
	e := &pq.DutyScheduled{
		Envelope: r.Envelope,
		Duty:     ref(o, "duty", true),
		Revision: o.UInt("revision", true, 0),
		Kind:     o.Enum("kind", true, "committee", "proposal"),
		Slot:     o.UInt("slot", true, 0),
		Known:    timeOf(o, "known", true),
	}
	if r.Envelope.GetSchemaVersion() != SchemaVersion {
		e.ScheduledPublishUnixNs = o.UnixNano("scheduled_publish_unix_ns", true)
		committee := e.GetKind() == "committee"
		e.CollectionUnixNs = o.UnixNano("collection_unix_ns", committee)
		e.CommitteeIndex = o.UInt("committee_index", committee, 0)
		e.CommitteeMembers = o.UInt("committee_members", committee, 1)
		e.CommitteesPerSlot = o.UInt("committees_per_slot", committee, 1)
		e.AggregatorPosition = o.UInt("aggregator_position", false, 0)
	} else {
		e.CollectionUnixNs = o.UnixNano("collection_unix_ns", false)
		e.BroadcastUnixNs = o.UnixNano("broadcast_unix_ns", false)
		e.ProposalUnixNs = o.UnixNano("proposal_unix_ns", false)
		e.CommitteeIndex = o.UInt("committee_index", false, 0)
		e.CommitteeMembers = o.UInt("committee_members", false, 1)
		e.CommitteesPerSlot = o.UInt("committees_per_slot", false, 1)
		e.AggregatorPosition = o.UInt("aggregator_position", false, 0)
	}
	// Done rejects old schedule attributes in 0.4 and new attributes in 0.3.
	return e
}

func dutyCompleted(o *otlp.Object, r *otlp.Record) *pq.DutyCompleted {
	e := &pq.DutyCompleted{
		Envelope:           r.Envelope,
		Duty:               ref(o, "duty", true),
		Revision:           o.UInt("revision", true, 0),
		Kind:               o.Enum("kind", true, "committee", "proposal"),
		Slot:               o.UInt("slot", true, 0),
		Terminal:           timeOf(o, "terminal", true),
		Outcome:            o.Enum("outcome", true, "published", "suppressed", "no_inputs", "empty", "unavailable", "failed", "cancelled", "superseded", "missed_deadline"),
		Reason:             o.Enum("reason", true, reasons...),
		CollectionClosed:   point(o, "collection_closed", false),
		AvailableSigners:   o.UInt("available_signers", false, 0),
		SelectedSigners:    o.UInt("selected_signers", false, 0),
		SelectionTime:      point(o, "selection_time", false),
		ParentRoot:         o.Match("parent_root", false, rootPattern),
		Publication:        ref(o, "publication", false),
		PublishedAt:        point(o, "published_at", false),
		AttestationRecords: o.UInt("attestation_records", false, 0),
	}

	if r.Envelope.GetSchemaVersion() != SchemaVersion {
		if e.GetOutcome() == "missed_deadline" {
			e.DeadlineUnixNs = o.UnixNano("deadline_unix_ns", true)
			if e.GetReason() != "deadline" {
				o.Decoder().Fail(o.Path("reason"), "missed_deadline requires deadline")
			}

			if o.Has("published_at") || o.Has("publication") {
				o.Decoder().Fail(o.Path("outcome"), "abandoned duty cannot have a publication")
			}
		}

		if e.GetKind() == "committee" && !o.Has("collection_closed") {
			o.Decoder().Fail(o.Path("collection_closed"), "required for committee duty")
		}

		if e.GetKind() == "proposal" {
			for _, key := range []string{"selection_time", "selected_operations", "reused_messages"} {
				if !o.Has(key) {
					o.Decoder().Fail(o.Path(key), "required for proposal duty")
				}
			}
		}

		if e.GetOutcome() == "published" && e.GetPublishedAt().GetTime() == nil {
			o.Decoder().Fail(o.Path("published_at"), "published duty requires an observed publication time")
		}
		// Unconsumed late and inapplicable deadline fields are rejected by Done.
	} else {
		e.Late = o.Bool("late")
	}

	if refs, present := refList(o, "selected_operations", false); present {
		e.SelectedOperations = &pq.RefList{Refs: refs}
	}

	if values, present := o.List("reused_messages", false); present {
		e.ReusedMessages = &pq.MessageList{}

		for i, v := range values {
			m := o.Decoder().ObjectValue(o.Path("reused_messages")+"."+strconv.Itoa(i), v)
			e.ReusedMessages.Messages = append(e.ReusedMessages.Messages, messageFields(m, false))
		}
	}

	if values, present := o.List("claims_by_slot", false); present {
		e.ClaimsBySlot = &pq.SlotClaimsList{}

		for i, v := range values {
			c := o.Decoder().ObjectValue(o.Path("claims_by_slot")+"."+strconv.Itoa(i), v)
			e.ClaimsBySlot.SlotClaims = append(e.ClaimsBySlot.SlotClaims, &pq.SlotClaims{
				Slot:   c.UInt("slot", true, 0),
				Claims: c.UInt("claims", true, 0),
			})
			c.Done()
		}
	}

	return e
}

func aggregateTraffic(o *otlp.Object, r *otlp.Record) *pq.AggregateTraffic {
	e := &pq.AggregateTraffic{
		Envelope:    r.Envelope,
		Topic:       o.String("topic", true),
		WindowStart: timeOf(o, "window_start", true),
		BucketNs:    o.Decimal("bucket_ns", true),
		RxScope:     trafficScope(o, "rx_scope", "all_received_copies"),
		TxScope:     trafficScope(o, "tx_scope", "per_recipient"),
	}

	if e.GetBucketNs() != nil && e.GetBucketNs().GetValue() != 100_000_000 {
		o.Decoder().Fail(o.Path("bucket_ns"), "must be 100000000")
	}

	values, _ := o.List("buckets", true)
	if len(values) != trafficBuckets {
		o.Decoder().Fail(o.Path("buckets"), "want %d buckets, got %d", trafficBuckets, len(values))
	}

	for i, v := range values {
		b := o.Decoder().ObjectValue(o.Path("buckets")+"."+strconv.Itoa(i), v)
		e.Buckets = append(e.Buckets, &pq.TrafficBucket{Rx: trafficCounts(b, "rx"), Tx: trafficCounts(b, "tx")})
		b.Done()
	}

	return e
}

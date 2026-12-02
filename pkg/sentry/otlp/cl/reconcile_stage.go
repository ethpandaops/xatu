package cl

import (
	"errors"
	"reflect"
)

// Stages describe actual native results, not a continuation of a retained
// processing attempt. Resolve only carried references, without imposing the
// processing terminal/two-slot limit or a total order on DA, EL and import.
func reconcileStage(r, ctx map[string]any, contexts, receipts, attempts map[string]map[string]any, result *Reconciliation) error {
	d := object(r, "data")
	if ctx != nil {
		hook := map[string]string{"import": "import", "data_availability": "payload_available", "execution": "execution_validation"}[text(d, "stage")]

		coverage, _ := object(ctx, "data")["coverage"].([]any)
		for _, v := range coverage {
			c, _ := v.(map[string]any)
			if text(c, "object_kind") == text(d, "object_kind") && text(object(object(c, "hooks"), hook), "status") != "available" {
				return errors.New("stage contradicts declared hook coverage")
			}
		}
	}

	for _, link := range []struct {
		field, time string
		table       map[string]map[string]any
		missing     *int
	}{
		{"related_receipt", "received", receipts, &result.UnresolvedStageReceipts},
		{relatedAttemptField, admittedField, attempts, &result.UnresolvedStageAttempts},
	} {
		ref := object(d, link.field)
		if text(ref, "missing") != "" {
			continue
		}

		target := link.table[text(ref, "process_id")+"/"+text(ref, "id")]
		if target == nil {
			(*link.missing)++

			continue
		}

		td := object(target, "data")
		if text(target, "node_id") != text(r, "node_id") || text(td, "object_kind") != text(d, "object_kind") {
			return errors.New("stage reference node/kind conflict")
		}

		if number(object(d, "observed"), "mono_ns") < number(object(td, link.time), "mono_ns") {
			return errors.New("stage precedes its cause")
		}

		original, message := object(td, "message"), object(d, "message")
		if text(original, "gossip_id") != "" && text(message, "gossip_id") != "" && !reflect.DeepEqual(original, message) {
			return errors.New("stage reference message conflict")
		}

		for key, value := range object(td, "object") {
			other, exists := object(d, "object")[key]
			if !exists {
				continue
			}

			if _, missing := value.(map[string]any); missing {
				continue
			}

			if _, missing := other.(map[string]any); missing {
				continue
			}

			if !reflect.DeepEqual(value, other) {
				return errors.New("stage reference object conflict")
			}
		}

		targetContext := contexts[text(target, "process_id")+"/"+text(target, "context_id")]
		if ctx != nil && targetContext != nil && !reflect.DeepEqual(object(object(ctx, "data"), "chain"), object(object(targetContext, "data"), "chain")) {
			return errors.New("stage reference network conflict")
		}

		if link.field == relatedAttemptField && text(object(d, "related_receipt"), "id") != "" && !reflect.DeepEqual(object(td, "receipt"), object(d, "related_receipt")) {
			return errors.New("stage receipt and attempt disagree")
		}
	}

	return nil
}

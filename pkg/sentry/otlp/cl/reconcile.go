package cl

import (
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
)

// Reconciliation is an offline bounded-window result, not an ingestion filter.
// Missing references are retained; export order never determines validity.
type Reconciliation struct {
	UnresolvedStageReceipts int `json:"unresolved_stage_receipts"` //nolint:tagliatelle // Published contract diagnostic key.
	UnresolvedStageAttempts int `json:"unresolved_stage_attempts"` //nolint:tagliatelle // Published contract diagnostic key.
	UnresolvedContexts      int `json:"unresolved_contexts"`       //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
	UnresolvedReceipts      int `json:"unresolved_receipts"`       //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
}

// CheckSequence validates a caller-bounded analysis window, accepting exact
// retries and reordered contexts while flagging conflicting identities. Do not
// use this as a prerequisite for receiver admission: context may arrive later.
func CheckSequence(records []map[string]any) (Reconciliation, error) {
	result := Reconciliation{}
	seen := map[string]string{}
	contexts := map[string]map[string]any{}
	receipts := map[string]map[string]any{}
	attempts := map[string]map[string]any{}
	ids := map[string]bool{}
	unique := []map[string]any{}

	for _, r := range records {
		if err := Validate(r); err != nil {
			return result, err
		}

		raw, _ := json.Marshal(r)

		key := text(r, "process_id") + "/" + fmt.Sprint(r["event_seq"])
		if old, ok := seen[key]; ok {
			if old != string(raw) {
				return result, errors.New("conflicting export retry")
			}

			continue
		}

		seen[key] = string(raw)

		unique = append(unique, r)
		d := object(r, "data")
		name := text(r, "event_name")

		contextKey := text(r, "process_id") + "/" + text(r, "context_id")
		if name == eventContext {
			if old, ok := contexts[contextKey]; ok && !reflect.DeepEqual(object(old, "data"), d) {
				return result, errors.New("mutable CL context")
			}

			contexts[contextKey] = r

			continue
		}

		field := "publication"

		switch name {
		case eventReceived:
			field = receiptField
		case eventProcessed:
			field = attemptField
		case eventStage:
			field = "stage_id"
		}

		ref := object(d, field)

		key = field + "/" + text(ref, "process_id") + "/" + text(ref, "id")
		if ids[key] {
			return result, errors.New("reused lifecycle ID")
		}

		ids[key] = true

		if field == attemptField {
			attempts[text(ref, "process_id")+"/"+text(ref, "id")] = r
		}
		if field == receiptField {
			receipts[text(ref, "process_id")+"/"+text(ref, "id")] = r
		}
	}

	knownMessages := map[string]map[string]any{}
	resolved := map[string]map[string]any{}

	for _, r := range unique {
		d := object(r, "data")
		name := text(r, "event_name")

		ctx := contexts[text(r, "process_id")+"/"+text(r, "context_id")]
		if ctx == nil {
			result.UnresolvedContexts++
		} else if name != eventContext {
			if err := validateCoverage(r, ctx); err != nil {
				return result, err
			}
		}

		message := object(d, "message")

		obj := object(d, "object")
		if err := validateMessageIdentity(ctx, message, obj, knownMessages); err != nil {
			return result, err
		}

		if name == eventStage {
			if err := reconcileStage(r, ctx, contexts, receipts, attempts, &result); err != nil {
				return result, err
			}
		}
		if name != eventProcessed {
			continue
		}

		ref := object(d, receiptField)
		key := text(ref, "process_id") + "/" + text(ref, "id")

		rec := receipts[key]
		if rec == nil {
			result.UnresolvedReceipts++

			continue
		}

		rd := object(rec, "data")
		if text(rec, "context_id") != text(r, "context_id") || text(rd, "object_kind") != text(d, "object_kind") {
			return result, errors.New("receipt context/kind changed")
		}

		original := object(rd, "message")

		if text(message, "gossip_id") != "" {
			if old, ok := resolved[key]; ok && !reflect.DeepEqual(old, message) {
				return result, errors.New("conflicting resolved receipt IDs")
			}

			resolved[key] = message
		}

		if !reflect.DeepEqual(original, message) && (text(original, "missing") != "not_exposed" || text(message, "gossip_id") == "") {
			return result, errors.New("known receipt message changed")
		}

		received := number(object(rd, "received"), "mono_ns")
		for _, key := range []string{admittedField, "decode_started", "decode_finished", "validation_started", "validation_finished", terminalField} {
			p := object(d, key)
			if observed(p) && number(p, "mono_ns") < received {
				return result, errors.New("processing before receipt")
			}
		}
	}

	return result, nil
}

func validateCoverage(r, ctx map[string]any) error {
	d := object(r, "data")
	name := text(r, "event_name")
	covered := false

	coverage, ok := object(ctx, "data")["coverage"].([]any)
	if !ok {
		return errors.New("CL context coverage is not a list")
	}

	for _, value := range coverage {
		c, ok := value.(map[string]any)
		if !ok {
			return errors.New("CL coverage is not an object")
		}

		if text(c, "object_kind") != text(d, "object_kind") {
			continue
		}

		covered = true
		check := ""

		field := ""

		switch name {
		case eventReceived:
			field = "receive_sources"
			check = text(d, "source")
		case eventPublished:
			field = "publication_roles"
			check = text(d, "role")
		}

		if field != "" {
			found := false

			values, ok := c[field].([]any)
			if !ok {
				return errors.New("CL coverage paths are not a list")
			}

			for _, v := range values {
				if v == check {
					found = true
				}
			}

			if !found {
				return errors.New("CL path outside declared coverage")
			}
		}
	}

	if !covered {
		return errors.New("CL object outside coverage")
	}

	return nil
}

func validateMessageIdentity(ctx, message, obj map[string]any, knownMessages map[string]map[string]any) error {
	if ctx != nil && text(message, "gossip_id") != "" && text(obj, "kind") != "" {
		cd := object(ctx, "data")
		chain := object(cd, "chain")

		keyJSON, _ := json.Marshal([]any{chain["genesis_validators_root"], chain["genesis_time_unix_seconds"], cd["protocol"], cd["gossip_id_rule"], message["topic"], message["gossip_id"]})

		k := string(keyJSON)
		if knownMessages[k] == nil {
			knownMessages[k] = map[string]any{}
		}

		for field, value := range obj {
			if _, gap := value.(map[string]any); gap {
				continue
			}

			old, ok := knownMessages[k][field]
			if ok && !reflect.DeepEqual(old, value) {
				return errors.New("conflicting CL message object identity")
			}

			knownMessages[k][field] = value
		}
	}

	return nil
}

package traffic

import (
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"sort"
)

// Reconciliation reports coverage, not network success. Invalid joins return an
// error: callers quarantine that bounded input rather than silently using it.
//
//nolint:tagliatelle // Public analysis output uses the measurement vocabulary.
type Reconciliation struct {
	UnresolvedContexts int `json:"unresolved_contexts"`
	TrafficWindows     int `json:"traffic_windows"`
	InfraWindows       int `json:"infra_windows"`
	MissingFragments   int `json:"missing_fragments"`
}

func sameIdentity(a, b map[string]any) bool {
	for _, k := range []string{"node_id", "service_name", "mode", "process_id"} {
		if a[k] != b[k] {
			return false
		}
	}

	return true
}
func contextKey(r map[string]any) string {
	family := "bandwidth"
	if IsInfra(Text(r, "event_name")) {
		family = "infra"
	}

	return family + "/" + Text(r, "process_id") + "/" + Text(r, "context_id")
}

// Reconcile validates a bounded, order-independent selection. Contexts are
// family-specific; unresolved context/window fragments survive storage and are
// reported as gaps. No receiver-global cache or presumed complete network exists.
//
//nolint:gocyclo // Bounded multi-pass reconciliation intentionally keeps shared identity state local.
func Reconcile(records []map[string]any) (Reconciliation, error) {
	var result Reconciliation
	if len(records) > 10000 {
		return result, errors.New("reconciliation record bound10000")
	}

	identities := map[string]map[string]any{}
	contexts := map[string]map[string]any{}
	anchors := map[string]any{}
	effective := map[string]map[uint64]string{}
	unique := []map[string]any{}
	size := 0

	for _, r := range records {
		if err := Validate(r); err != nil {
			return result, err
		}

		raw, _ := json.Marshal(r)

		size += len(raw)
		if size > 64<<20 {
			return result, errors.New("reconciliation64MiB bound")
		}

		pid := Text(r, "process_id")

		id := fmt.Sprintf("%s/%d", pid, Num(r, "event_seq"))
		if old, ok := identities[id]; ok {
			if !reflect.DeepEqual(old, r) {
				return result, errors.New("conflicting event identity")
			}

			continue
		}

		identities[id] = r
		unique = append(unique, r)

		name := Text(r, "event_name")
		if name != BandwidthContext && name != InfraContext {
			continue
		}

		key := contextKey(r)
		if old, ok := contexts[key]; ok && (!sameIdentity(old, r) || !reflect.DeepEqual(old["data"], r["data"])) {
			return result, errors.New("immutable context conflict")
		}

		contexts[key] = r
		if name == BandwidthContext {
			d := Obj(r, "data")

			anchor := []any{d["clock_anchor"], d["window_origin_mono_ns"]}
			if old, ok := anchors[pid]; ok && !reflect.DeepEqual(old, anchor) {
				return result, errors.New("observer reanchored")
			}

			anchors[pid] = anchor
			if effective[pid] == nil {
				effective[pid] = map[uint64]string{}
			}

			start := Num(d, "effective_from_mono_ns")
			if old, ok := effective[pid][start]; ok && old != key {
				return result, errors.New("competing effective contexts")
			}

			effective[pid][start] = key
		}
	}

	// A continued generation cannot silently change its kernel boundary or width.
	generations := map[string]any{}

	for _, c := range contexts {
		if Text(c, "event_name") != InfraContext {
			continue
		}

		d := Obj(c, "data")
		interfaces, _ := index(List(d, "interfaces"), "id")

		spaces, _ := index(List(d, "namespaces"), "id")
		for _, v := range List(d, "sources") {
			source := Map(v)
			iface := interfaces[Text(source, "interface_id")]
			space := spaces[Text(iface, "namespace_id")]
			key := Text(c, "process_id") + "/" + Text(source, "id") + "/" + Text(source, "generation")

			signature := []any{source["kind"], source["tc_handle"], source["tc_parent"], source["tc_kind"], source["metrics"], iface["ifindex"], space["device"], space["inode"]}
			if old, ok := generations[key]; ok && !reflect.DeepEqual(old, signature) {
				return result, errors.New("continued source generation changed boundary/metrics")
			}

			generations[key] = signature
		}
	}

	windows := map[string]map[string]any{}
	groups := map[string][]map[string]any{}

	type counter struct{ time, value uint64 }

	counters := map[string][]counter{}

	for _, r := range unique {
		name := Text(r, "event_name")
		if name == BandwidthContext || name == InfraContext {
			continue
		}

		d := Obj(r, "data")

		ctx := contexts[contextKey(r)]
		if ctx == nil {
			result.UnresolvedContexts++
		}

		if name == BandwidthSamples {
			start := Num(Obj(d, "window_start"), "mono_ns")

			key := fmt.Sprintf("%s/%d", Text(r, "process_id"), start)
			if _, ok := windows[key]; ok {
				return result, errors.New("multiple process/window records")
			}

			windows[key] = r
			result.TrafficWindows++

			if ctx != nil {
				if err := bandwidthJoin(r, ctx); err != nil {
					return result, err
				}

				for t, c := range effective[Text(r, "process_id")] {
					if t <= start && t > Num(Obj(ctx, "data"), "effective_from_mono_ns") && c != contextKey(r) {
						return result, errors.New("superseded context")
					}
				}
			}
		} else {
			key := fmt.Sprintf("%s/%d", contextKey(r), Num(d, "window_seq"))
			groups[key] = append(groups[key], r)

			if ctx == nil {
				continue
			}

			if err := infraContextInterval(r, ctx, contexts); err != nil {
				return result, err
			}

			if err := infraJoin(r, ctx); err != nil {
				return result, err
			}

			sources, _ := index(List(Obj(ctx, "data"), "sources"), "id")
			for _, v := range List(d, "observations") {
				o := Map(v)
				s := sources[Text(o, "source_id")]

				metrics := List(s, "metrics")
				for i, value := range List(o, "values") {
					if _, ok := value.(string); !ok {
						continue
					}

					m := Map(metrics[i])
					if Text(m, "kind") != "counter" {
						continue
					}

					k := Text(r, "process_id") + "/" + Text(s, "id") + "/" + Text(s, "generation") + "/" + Text(m, "name")
					n, _ := Uint(value)
					counters[k] = append(counters[k], counter{Num(o, "read_start_mono_ns"), n})
				}
			}
		}
	}

	result.InfraWindows = len(groups)
	for _, group := range groups {
		first := Obj(group[0], "data")
		indices := map[uint64]bool{}
		sourceIDs := map[string]bool{}

		for _, r := range group {
			d := Obj(r, "data")

			id := Num(d, "fragment_index")
			if indices[id] {
				return result, errors.New("duplicate fragment")
			}

			indices[id] = true

			for _, k := range []string{"fragment_count", "start_anchor", "anchor", "clock_continuity", "window_start_mono_ns", "window_end_mono_ns"} {
				if !reflect.DeepEqual(first[k], d[k]) {
					return result, errors.New("fragment headers differ")
				}
			}

			for _, v := range List(d, "source_results") {
				sid := Text(Map(v), "source_id")
				if sourceIDs[sid] {
					return result, errors.New("source split across fragments")
				}

				sourceIDs[sid] = true
			}
		}

		rawCount := Num(first, "fragment_count")
		if rawCount > 32 {
			return result, errors.New("fragment count exceeds bound")
		}

		count := int(rawCount)

		result.MissingFragments += count - len(indices)
		if ctx := contexts[contextKey(group[0])]; ctx != nil && len(indices) == count {
			sources, _ := index(List(Obj(ctx, "data"), "sources"), "id")
			if len(sourceIDs) != len(sources) {
				return result, errors.New("missing source summaries")
			}
		}
	}

	for _, values := range counters {
		sort.Slice(values, func(i, j int) bool { return values[i].time < values[j].time })

		for i := 1; i < len(values); i++ {
			if values[i].value < values[i-1].value {
				return result, errors.New("counter decreased without generation")
			}
		}
	}

	return result, nil
}

func infraContextInterval(r, c map[string]any, contexts map[string]map[string]any) error {
	d := Obj(r, "data")
	start, end := Num(d, "window_start_mono_ns"), Num(d, "window_end_mono_ns")
	effective := Num(Obj(Obj(c, "data"), "observed_at"), "mono_ns")
	retired := ^uint64(0)

	for _, other := range contexts {
		if Text(other, "event_name") == InfraContext && Text(other, "process_id") == Text(c, "process_id") && Text(other, "context_id") != Text(c, "context_id") {
			at := Num(Obj(Obj(other, "data"), "observed_at"), "mono_ns")
			if at == effective {
				return errors.New("competing infra contexts")
			}

			if at > effective && at < retired {
				retired = at
			}
		}
	}

	expected := uint64(0)

	for tick := start; tick < end; tick += BucketNS {
		if tick >= effective && tick < retired {
			expected++
		}
	}

	for _, v := range List(d, "source_results") {
		if Num(Map(v), "expected_polls") != expected {
			return errors.New("expected polls differ from context-active ticks")
		}
	}

	for _, v := range List(d, "observations") {
		at := Num(Map(v), "read_start_mono_ns")
		if at < effective || at >= retired {
			return errors.New("read outside context active interval")
		}
	}

	return nil
}

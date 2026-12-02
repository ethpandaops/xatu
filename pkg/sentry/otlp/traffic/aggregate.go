package traffic

import (
	"errors"
	"fmt"
	"reflect"
	"sort"
)

// CanonicalAggregateRow is an analysis output, not a new telemetry wire shape.
// UInt64 values remain exact in Go; JSON quotes them for downstream JS safety.
//
//nolint:tagliatelle // Public analysis output uses the measurement vocabulary.
type CanonicalAggregateRow struct {
	ProcessID    string  `json:"process_id"`
	WindowMonoNS uint64  `json:"window_mono_ns,string"`
	Bucket       int     `json:"bucket"`
	Direction    string  `json:"direction"`
	Source       string  `json:"source"`
	PayloadBytes *string `json:"payload_bytes"`
	Units        *string `json:"units"`
}

// CanonicalAggregates consumes validated stored PQ records plus new traffic
// records. Missing contexts and incomplete topic sets cannot authorize fallback.
// The input must be a bounded time/process selection, not a whole network dump.
//
//nolint:gocyclo // Keep the bounded canonical-source decision path together for auditability.
func CanonicalAggregates(records []map[string]any) ([]CanonicalAggregateRow, error) {
	trafficRecords := []map[string]any{}
	contexts := map[string]map[string]any{}
	pqContexts := map[string]map[string]any{}
	windows := map[string]map[string]any{}
	legacy := map[string]map[string]map[string]any{}
	identities := map[string]map[string]any{}

	type window struct {
		pid   string
		start uint64
	}

	work := map[string]window{}

	if len(records) > 10000 {
		return nil, errors.New("aggregate selection record bound")
	}

	for _, r := range records {
		id := fmt.Sprintf("%s/%d", Text(r, "process_id"), Num(r, "event_seq"))
		if old, ok := identities[id]; ok {
			if !reflect.DeepEqual(old, r) {
				return nil, errors.New("conflicting source identity")
			}

			continue
		}

		identities[id] = r
		name := Text(r, "event_name")
		pid := Text(r, "process_id")
		key := pid + "/" + Text(r, "context_id")
		d := Obj(r, "data")

		switch name {
		case BandwidthContext:
			trafficRecords = append(trafficRecords, r)
			contexts[key] = r
		case BandwidthSamples:
			trafficRecords = append(trafficRecords, r)
			start := Num(Obj(d, "window_start"), "mono_ns")
			w := fmt.Sprintf("%s/%d", pid, start)
			windows[w] = r
			work[w] = window{pid, start}
		case "pq.context":
			if old := pqContexts[key]; old != nil && (!sameIdentity(old, r) || !reflect.DeepEqual(old["data"], r["data"])) {
				return nil, errors.New("conflicting PQ context")
			}

			pqContexts[key] = r
		case "pq.aggregate_traffic":
			start := Num(Obj(d, "window_start"), "mono_ns")

			w := fmt.Sprintf("%s/%d", pid, start)
			if legacy[w] == nil {
				legacy[w] = map[string]map[string]any{}
			}

			topic := Text(d, "topic")
			if old := legacy[w][topic]; old != nil && !reflect.DeepEqual(old, r) {
				return nil, errors.New("multiple legacy topic/window records")
			}

			legacy[w][topic] = r
			work[w] = window{pid, start}
		}
	}

	if _, err := Reconcile(trafficRecords); err != nil {
		return nil, err
	}

	keys := make([]string, 0, len(work))
	for k := range work {
		keys = append(keys, k)
	}

	sort.Strings(keys)

	out := []CanonicalAggregateRow{}

	for _, key := range keys {
		w := work[key]
		r := windows[key]

		var c map[string]any
		if r != nil {
			c = contexts[w.pid+"/"+Text(r, "context_id")]
		} else {
			for _, candidate := range contexts {
				if Text(candidate, "process_id") == w.pid && Num(Obj(candidate, "data"), "effective_from_mono_ns") <= w.start && (c == nil || Num(Obj(candidate, "data"), "effective_from_mono_ns") > Num(Obj(c, "data"), "effective_from_mono_ns")) {
					c = candidate
				}
			}
		}

		var (
			agg         map[string]any
			descIndex   int
			declaration map[string]any
		)

		aligned := false

		if c != nil {
			for i, v := range List(Obj(c, "data"), "descriptors") {
				d := Map(v)
				if Text(d, "category") == "aggregate" && Text(d, "representation") == "complete_payload" {
					agg = d
					descIndex = i

					break
				}
			}

			declaration = Obj(Obj(c, "data"), "legacy_aggregate")

			pqc := pqContexts[w.pid+"/"+Text(declaration, "pq_context_id")]
			if Text(declaration, "mode") == "mirror" && pqc != nil && sameIdentity(c, pqc) {
				cd, pd := Obj(c, "data"), Obj(pqc, "data")
				aligned = Text(cd, "network") == Text(pd, "network") && Text(cd, "genesis_validators_root") == Text(pd, "genesis_root") && Text(cd, "genesis_time_unix_ns") == Text(pd, "genesis_unix_ns") && Text(cd, "slot_duration_ns") == Text(pd, "slot_ns")
			}
		}

		for bucket := 0; bucket < 10; bucket++ {
			for _, dir := range []string{directionRX, directionTX} {
				var current *AggregateValue

				if r != nil && c != nil {
					series := List(Obj(r, "data"), "series")
					current = aggregateValue(Obj(Map(List(Map(series[descIndex]), "buckets")[bucket]), dir), false)
				}

				same := aligned && Text(Obj(agg, dir), "status") == statusObserved
				prior := []*AggregateValue{}

				for _, topic := range List(declaration, "topics") {
					topicName, ok := topic.(string)
					if !ok {
						return nil, errors.New("invalid mirror topic")
					}

					p := legacy[key][topicName]
					if p == nil {
						prior = append(prior, nil)

						continue
					}

					pd := Obj(p, "data")
					scope := Obj(pd, dir+"_scope")

					basis := "per_recipient"
					if dir == directionRX {
						basis = "all_received_copies"
					}

					point := Obj(pd, "window_start")
					cd := Obj(c, "data")
					a := Obj(cd, "clock_anchor")

					origin := Num(cd, "window_origin_mono_ns")
					if !sameIdentity(c, p) || Text(p, "context_id") != Text(declaration, "pq_context_id") || Text(scope, "copy_basis") != basis || Text(scope, "payload_encoding") != "compressed" || Num(pd, "bucket_ns") != BucketNS || Text(point, "process_id") != w.pid || w.start < origin || (w.start-origin)%WindowNS != 0 || Num(point, "unix_ns") != Num(a, "unix_ns")+w.start-origin || len(List(pd, "buckets")) != 10 {
						same = false

						prior = append(prior, nil)

						continue
					}

					prior = append(prior, aggregateValue(Obj(Map(List(pd, "buckets")[bucket]), dir), true))
				}

				selection, err := SelectAggregate(current, prior, same)
				if err != nil {
					return nil, fmt.Errorf("%s bucket%d %s: %w", key, bucket, dir, err)
				}

				row := CanonicalAggregateRow{ProcessID: w.pid, WindowMonoNS: w.start, Bucket: bucket, Direction: dir, Source: selection.Source}
				if selection.Value != nil {
					b, n := fmt.Sprint(selection.Value.PayloadBytes), fmt.Sprint(selection.Value.Units)
					row.PayloadBytes = &b
					row.Units = &n
				}

				out = append(out, row)
			}
		}
	}

	return out, nil
}
func aggregateValue(v map[string]any, legacy bool) *AggregateValue {
	if v == nil || Text(v, "missing") != "" {
		return nil
	}

	key := "units"
	if legacy {
		key = "message_copies"
	}

	b, err := Uint(v["payload_bytes"])
	if err != nil {
		return nil
	}

	n, err := Uint(v[key])
	if err != nil {
		return nil
	}

	return &AggregateValue{PayloadBytes: b, Units: n}
}

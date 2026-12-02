package traffic

import (
	"errors"
	"fmt"
	"math"
	"reflect"
)

func validateBandwidth(r map[string]any) error {
	d := Obj(r, "data")

	pid := Text(r, "process_id")
	if Text(r, "event_name") == BandwidthContext {
		return bandwidthContext(d, pid)
	} else {
		p := Obj(d, "window_start")

		start := Num(p, "unix_ns")
		if Text(p, "process_id") != pid || start > math.MaxInt64-WindowNS || Num(r, "timestamp_unix_ns") != start+WindowNS {
			return errors.New("bandwidth nominal close/clock")
		}

		for i, v := range List(d, "series") {
			s := Map(v)
			if Num(s, "descriptor_id") != uint64(i) {
				return errors.New("series order")
			}

			for _, b := range List(s, "buckets") {
				for _, dir := range []string{directionRX, directionTX} {
					value := Obj(Map(b), dir)
					if Text(value, "missing") != "" {
						continue
					}

					bytes, err := Uint(value["payload_bytes"])
					if err != nil {
						return err
					}

					units, err := Uint(value["units"])
					if err != nil {
						return err
					}

					if units == 0 && bytes != 0 {
						return errors.New("bytes without units")
					}
				}
			}
		}
	}

	return nil
}
func bandwidthJoin(r, c map[string]any) error {
	if !sameIdentity(r, c) {
		return errors.New("bandwidth context identity mismatch")
	}

	d, ctx := Obj(r, "data"), Obj(c, "data")
	p := Obj(d, "window_start")
	start, origin := Num(p, "mono_ns"), Num(ctx, "window_origin_mono_ns")

	a := Obj(ctx, "clock_anchor")
	if start < Num(ctx, "effective_from_mono_ns") || start < origin || (start-origin)%WindowNS != 0 {
		return errors.New("window/context alignment")
	}

	delta := start - origin
	if Num(a, "unix_ns") > math.MaxInt64-delta || Num(p, "unix_ns") != Num(a, "unix_ns")+delta {
		return errors.New("window clock mapping changed")
	}

	series, desc := List(d, "series"), List(ctx, "descriptors")
	if len(series) != len(desc) {
		return errors.New("missing/extra descriptor series")
	}

	for i, v := range series {
		for _, b := range List(Map(v), "buckets") {
			for _, dir := range []string{directionRX, directionTX} {
				status := Text(Obj(Map(desc[i]), dir), "status")
				value := Obj(Map(b), dir)

				missing := Text(value, "missing")
				if status == statusObserved {
					if missing != "" && missing != "not_observed" {
						return errors.New("observed hook missing reason")
					}
				} else if !reflect.DeepEqual(value, map[string]any{"missing": status}) {
					return errors.New("unavailable hook fabricated count")
				}
			}
		}
	}

	return nil
}

// AggregateValue is one already-resolved aligned direction/bucket. Callers must
// establish context, topic completeness, representation, origin and scope first.
//
//nolint:tagliatelle // Public analysis output uses the measurement vocabulary.
type AggregateValue struct {
	PayloadBytes uint64 `json:"payload_bytes"`
	Units        uint64 `json:"units"`
}
type AggregateSelection struct {
	Source string          `json:"source"`
	Value  *AggregateValue `json:"value"`
}

// SelectAggregate never sums mirrored sources; complete disagreements fail.
func SelectAggregate(current *AggregateValue, legacy []*AggregateValue, aligned bool) (AggregateSelection, error) {
	var sum *AggregateValue
	if aligned && len(legacy) > 0 {
		sum = &AggregateValue{}
		for _, v := range legacy {
			if v == nil || math.MaxUint64-sum.PayloadBytes < v.PayloadBytes || math.MaxUint64-sum.Units < v.Units {
				sum = nil

				break
			}

			sum.PayloadBytes += v.PayloadBytes
			sum.Units += v.Units
		}
	}

	if current != nil {
		if sum != nil && *sum != *current {
			return AggregateSelection{}, fmt.Errorf("complete aggregate mirror disagrees")
		}

		return AggregateSelection{Source: "bandwidth", Value: current}, nil
	}

	if sum != nil {
		return AggregateSelection{Source: "legacy", Value: sum}, nil
	}

	return AggregateSelection{Source: statusUnknown}, nil
}

func bandwidthContext(d map[string]any, pid string) error {
	a := Obj(d, "clock_anchor")
	origin := Num(d, "window_origin_mono_ns")

	effective := Num(d, "effective_from_mono_ns")
	if Text(a, "process_id") != pid || Num(d, "slot_duration_ns") == 0 || effective < origin || (effective-origin)%WindowNS != 0 || origin != Num(a, "mono_ns") {
		return errors.New("bandwidth context clock/origin/effective boundary")
	}

	seen := map[string]bool{}
	complete := map[string]bool{}
	partials := map[string]bool{}

	var agg map[string]any

	for i, v := range List(d, "descriptors") {
		x := Map(v)
		cat, rep := Text(x, "category"), Text(x, "representation")

		key := cat + "/" + rep
		if Num(x, "id") != uint64(i) || seen[key] {
			return errors.New("descriptor order/overlap")
		}

		seen[key] = true

		if rep == "complete_payload" {
			complete[cat] = true

			if Text(x, "encoding") != "snappy" && Text(x, "encoding") != "uncompressed" {
				return errors.New("complete encoding")
			}

			if cat == "aggregate" {
				agg = x
			}
		} else {
			partials[rep] = true

			if cat != "data_availability" || Text(x, "encoding") != "opaque" {
				return errors.New("partial scope/encoding")
			}
		}
	}

	if len(complete) != 6 || (len(partials) != 0 && len(partials) != 2) {
		return errors.New("six complete categories and paired partial descriptors required")
	}

	legacy := Obj(d, "legacy_aggregate")
	topics := List(legacy, "topics")
	seenTopics := map[string]bool{}

	for _, v := range topics {
		s, _ := v.(string)
		if seenTopics[s] {
			return errors.New("duplicate legacy topic")
		}

		seenTopics[s] = true
	}

	switch Text(legacy, "mode") {
	case "mirror":
		if len(topics) == 0 || Text(legacy, "pq_context_id") == "" || Text(agg, "encoding") != "snappy" {
			return errors.New("mirror needs topics/context/snappy")
		}
	case "disabled":
		if len(topics) != 0 || legacy["pq_context_id"] != nil {
			return errors.New("disabled legacy has sources")
		}
	}

	return nil
}

package traffic

import (
	"errors"
	"fmt"
	"math"
	"math/big"
	"net"
	"reflect"
	"strings"
)

func point(p map[string]any) error {
	for _, k := range []string{"unix_ns", "mono_ns", "pair_span_ns"} {
		v, err := Uint(p[k])
		if err != nil || v > math.MaxInt64 {
			return fmt.Errorf("invalid point %s", k)
		}
	}

	return nil
}
func index(values []any, key string) (map[string]map[string]any, error) {
	out := map[string]map[string]any{}

	for _, v := range values {
		m := Map(v)

		id := Text(m, key)
		if _, ok := out[id]; ok {
			return nil, fmt.Errorf("duplicate %s %s", key, id)
		}

		out[id] = m
	}

	return out, nil
}
func hasString(a []any, s string) bool {
	for _, v := range a {
		if v == s {
			return true
		}
	}

	return false
}
func validateInfra(r map[string]any) error {
	d := Obj(r, "data")
	if Text(r, "event_name") == InfraContext {
		return infraContext(r)
	}

	start, end := Num(d, "window_start_mono_ns"), Num(d, "window_end_mono_ns")

	w := Num(d, "window_seq")
	if w > math.MaxInt64/WindowNS || start != w*WindowNS || end < start || end-start != WindowNS || Num(d, "fragment_index") >= Num(d, "fragment_count") {
		return errors.New("infra window/fragment bounds")
	}

	a, b := Obj(d, "start_anchor"), Obj(d, "anchor")
	if err := point(a); err != nil {
		return err
	}

	if err := point(b); err != nil {
		return err
	}

	if Num(a, "mono_ns") > Num(b, "mono_ns") || Text(r, "timestamp_unix_ns") != Text(b, "unix_ns") {
		return errors.New("infra anchors/timestamp")
	}

	summaries, err := index(List(d, "source_results"), "source_id")
	if err != nil {
		return err
	}

	obs := map[string][]map[string]any{}
	seen := map[string]bool{}

	for _, v := range List(d, "observations") {
		o := Map(v)

		sid := Text(o, "source_id")
		if summaries[sid] == nil {
			return errors.New("observation has no summary")
		}

		key := fmt.Sprintf("%s/%d", sid, Num(o, "poll_seq"))
		if seen[key] {
			return errors.New("duplicate poll")
		}

		seen[key] = true

		lo, hi := Num(o, "read_start_mono_ns"), Num(o, "read_end_mono_ns")
		if lo < start || lo >= end || hi < lo || Num(o, "poll_seq") != lo/BucketNS || lo < Num(a, "mono_ns") || hi > Num(b, "mono_ns") {
			return errors.New("infra read/poll/anchor bounds")
		}

		for _, value := range List(o, "values") {
			if _, ok := value.(string); ok {
				if _, err := Uint(value); err != nil {
					return err
				}

				if Text(o, "status") != readOK && Text(o, "status") != "partial_dump" {
					return errors.New("failed read has numeric value")
				}
			}
		}

		obs[sid] = append(obs[sid], o)
	}

	return infraSummaries(summaries, obs)
}
func infraContext(r map[string]any) error {
	d := Obj(r, "data")
	h := Obj(d, "host")

	clock := Obj(d, "clock")
	if Text(r, "node_id") != "infra/"+Text(h, "id") || Text(r, "timestamp_unix_ns") != Text(Obj(d, "observed_at"), "unix_ns") || Text(clock, "source_process_id") != Text(r, "process_id") {
		return errors.New("infra context identity/time")
	}

	if err := point(Obj(d, "observed_at")); err != nil {
		return err
	}

	if Num(clock, "wall_resolution_ns") == 0 || Num(clock, "monotonic_resolution_ns") == 0 || Num(Obj(d, "schedule"), "reconcile_interval_ns") == 0 || Num(Obj(d, "schedule"), "reconcile_interval_ns") > 60*WindowNS {
		return errors.New("infra clock/reconcile bounds")
	}

	ix := map[string]map[string]map[string]any{}

	for _, k := range []string{"containers", "services", "namespaces", "interfaces", "sources"} {
		key := "id"
		if k == "services" {
			key = "service_id"
		}

		v, err := index(List(d, k), key)
		if err != nil {
			return err
		}

		ix[k] = v
	}

	if err := infraMappings(ix); err != nil {
		return err
	}

	if err := infraSources(ix); err != nil {
		return err
	}

	if err := infraClassifiers(d, ix); err != nil {
		return err
	}

	caps := List(h, "provider_caps")
	if (Text(h, "cap_status") == "declared") != (len(caps) > 0) {
		return errors.New("provider cap declaration")
	}

	for _, v := range caps {
		c := Map(v)
		if _, err := Uint(c["bps"]); err != nil {
			return err
		}

		from, to := Text(c, "valid_from_unix_ns"), Text(c, "valid_until_unix_ns")
		if from != "" && to != "" && Num(c, "valid_from_unix_ns") > Num(c, "valid_until_unix_ns") {
			return errors.New("provider cap interval")
		}
	}

	return nil
}
func infraJoin(r, c map[string]any) error {
	if !sameIdentity(r, c) {
		return errors.New("infra context identity mismatch")
	}

	d, ctx := Obj(r, "data"), Obj(c, "data")
	sources, _ := index(List(ctx, "sources"), "id")
	a, b := Obj(d, "start_anchor"), Obj(d, "anchor")

	delta := new(big.Int).Sub(new(big.Int).SetUint64(Num(b, "unix_ns")), new(big.Int).SetUint64(Num(a, "unix_ns")))
	mono := new(big.Int).Sub(new(big.Int).SetUint64(Num(b, "mono_ns")), new(big.Int).SetUint64(Num(a, "mono_ns")))
	delta.Sub(delta, mono).Abs(delta)

	tolerance := big.NewInt(1000000)
	for _, n := range []uint64{Num(a, "pair_span_ns"), Num(b, "pair_span_ns"), Num(Obj(ctx, "clock"), "wall_resolution_ns"), Num(Obj(ctx, "clock"), "wall_resolution_ns")} {
		tolerance.Add(tolerance, new(big.Int).SetUint64(n))
	}

	status := "within_tolerance"
	if delta.Cmp(tolerance) > 0 {
		status = "discontinuity"
	}

	if Text(d, "clock_continuity") != statusUnknown && Text(d, "clock_continuity") != status {
		return errors.New("clock continuity flag")
	}

	for _, v := range List(d, "source_results") {
		if sources[Text(Map(v), "source_id")] == nil {
			return errors.New("summary absent from context")
		}
	}

	for _, v := range List(d, "observations") {
		o := Map(v)

		s := sources[Text(o, "source_id")]
		if s == nil {
			return errors.New("observation source absent")
		}

		values, metrics := List(o, "values"), List(s, "metrics")
		if len(values) != len(metrics) {
			return errors.New("metric vector mismatch")
		}

		for i, x := range values {
			m := Map(metrics[i])
			if Text(m, "availability") == notExposed {
				if !reflect.DeepEqual(x, map[string]any{"missing": notExposed}) {
					return errors.New("unavailable metric fabricated value")
				}

				continue
			}

			if _, ok := x.(string); ok {
				n, err := Uint(x)
				if err != nil {
					return err
				}

				width := Num(m, "width_bits")
				if width < 64 && n >= (uint64(1)<<width) {
					return errors.New("counter width overflow")
				}
			} else if Text(o, "status") == readOK || Text(Map(x), "missing") == notExposed {
				return errors.New("dynamic missing value mismatch")
			}
		}
	}

	return nil
}

type graphIndex = map[string]map[string]map[string]any

func infraMappings(ix graphIndex) error {
	if err := infraContainers(ix); err != nil {
		return err
	}

	for _, s := range ix["services"] {
		for _, v := range List(s, "container_ids") {
			id, ok := v.(string)
			if !ok || ix["containers"][id] == nil {
				return errors.New("service container")
			}
		}

		for _, v := range List(s, "namespace_ids") {
			id, ok := v.(string)
			if !ok {
				return errors.New("invalid namespace reference")
			}

			n := ix["namespaces"][id]
			if n == nil || !hasString(List(n, "service_ids"), Text(s, "service_id")) {
				return errors.New("namespace service mapping")
			}

			if Text(s, "attribution") == "dedicated_namespace" && (len(List(n, "service_ids")) != 1 || n["is_host"] == true) {
				return errors.New("false dedicated namespace")
			}
		}

		if Text(s, "resolution") == "resolved" {
			if len(List(s, "container_ids")) == 0 || len(List(s, "namespace_ids")) == 0 {
				return errors.New("empty resolved service")
			}
		} else if Text(s, "attribution") != statusUnknown {
			return errors.New("unresolved service attribution")
		}
	}

	for _, n := range ix["namespaces"] {
		for _, k := range []string{"device", "inode"} {
			if _, err := Uint(n[k]); err != nil {
				return err
			}
		}

		for _, v := range List(n, "service_ids") {
			id, ok := v.(string)
			if !ok || ix["services"][id] == nil {
				return errors.New("namespace service reference")
			}
		}
	}

	for _, i := range ix["interfaces"] {
		if ix["namespaces"][Text(i, "namespace_id")] == nil {
			return errors.New("interface namespace")
		}

		for _, k := range []string{"master_id", "peer_id", "redirect_from_id"} {
			if ref := Text(i, k); ref != "" && ix["interfaces"][ref] == nil {
				return errors.New("interface relation")
			}
		}
	}

	return nil
}
func infraSources(ix graphIndex) error {
	boundaries := map[string]bool{}

	for _, s := range ix["sources"] {
		if ix["interfaces"][Text(s, "interface_id")] == nil {
			return errors.New("source interface")
		}

		link := Text(s, "kind") == "link"
		if (Text(s, "tc_handle") != "") == link || (Text(s, "tc_kind") != "") == link {
			return errors.New("TC handle/kind applicability")
		}

		key := Text(s, "interface_id") + "/" + Text(s, "kind") + "/" + Text(s, "tc_handle") + "/" + Text(s, "tc_parent")
		if boundaries[key] {
			return errors.New("duplicate kernel boundary")
		}

		boundaries[key] = true

		metrics, err := index(List(s, "metrics"), "name")
		if err != nil {
			return err
		}

		for name, m := range metrics {
			if (strings.HasPrefix(name, "rx_") || strings.HasPrefix(name, "tx_")) != link {
				return errors.New("metric source kind")
			}

			if (Text(m, "availability") == "available") != (m["width_bits"] != nil) {
				return errors.New("metric width availability")
			}

			kind := "counter"
			if name == "backlog_bytes" || name == "qlen_packets" {
				kind = "gauge"
			}

			unit := "packets"
			if strings.HasSuffix(name, "bytes") {
				unit = "bytes"
			}

			if name == "overlimits" {
				unit = "events"
			}

			if Text(m, "kind") != kind || Text(m, "unit") != unit {
				return errors.New("metric type/unit")
			}
		}

		cfg := Obj(s, "config")
		if err := point(Obj(cfg, "observed_at")); err != nil {
			return err
		}

		if _, err := index(List(cfg, "parameters"), "name"); err != nil {
			return err
		}

		if (Text(cfg, "status") == "unavailable" || Text(cfg, "status") == "not_applicable") && len(List(cfg, "parameters")) != 0 {
			return errors.New("unavailable config values")
		}

		for _, v := range List(cfg, "parameters") {
			p := Map(v)

			n, err := Uint(p["value"])
			if err != nil {
				return err
			}

			if Text(p, "name") == "netem_loss_ppm" && n > 1000000 {
				return errors.New("netem loss range")
			}
		}
	}

	return nil
}
func infraClassifiers(d map[string]any, ix graphIndex) error {
	for _, v := range List(d, "classifiers") {
		f := Map(v)
		if ix["interfaces"][Text(f, "interface_id")] == nil {
			return errors.New("classifier interface")
		}

		if err := point(Obj(f, "observed_at")); err != nil {
			return err
		}

		if id := Text(f, "default_class_source_id"); id != "" && Text(ix["sources"][id], "kind") != sourceClass {
			return errors.New("default class")
		}

		var prev uint64

		for _, v := range List(f, "rules") {
			r := Map(v)
			if Num(r, "priority") < prev {
				return errors.New("classifier order")
			}

			prev = Num(r, "priority")

			sel, act := Obj(r, "selector"), Obj(r, "action")
			if Text(sel, "kind") == "prefix" {
				if _, _, err := net.ParseCIDR(Text(sel, "cidr")); err != nil {
					return err
				}
			}

			switch Text(act, "kind") {
			case sourceClass:
				if Text(ix["sources"][Text(act, "source_id")], "kind") != sourceClass {
					return errors.New("class action")
				}
			case "redirect":
				if ix["interfaces"][Text(act, "interface_id")] == nil {
					return errors.New("redirect")
				}
			}

			if (Text(sel, "kind") == "unsupported" || Text(act, "kind") == "unsupported") && Text(f, "status") == "complete" {
				return errors.New("unsupported complete classifier")
			}
		}
	}

	return nil
}

func infraSummaries(summaries map[string]map[string]any, obs map[string][]map[string]any) error {
	for id, s := range summaries {
		n, attempt := Num(s, "expected_polls"), Num(s, "attempted_polls")
		if attempt != uint64(len(obs[id])) || n != attempt+Num(s, "missed_polls") {
			return errors.New("poll counts mismatch")
		}

		allOK := true

		for _, o := range obs[id] {
			if Text(o, "status") != readOK {
				allOK = false
			}
		}

		status := "partially_observed"

		switch {
		case n == 0:
			status = "not_applicable"
		case attempt == 0:
			status = "not_observed"
		case attempt == n && allOK:
			status = statusObserved
		}

		if Text(s, "status") != status || (Text(s, "reason") == "none" && status != statusObserved) {
			return errors.New("source summary status/reason mismatch")
		}
	}

	return nil
}

func infraContainers(ix graphIndex) error {
	for _, c := range ix["containers"] {
		if n := Text(c, "namespace_id"); n != "" && ix["namespaces"][n] == nil {
			return errors.New("container namespace")
		}

		image := Obj(c, "image")
		if Text(image, "repo_digests_status") != statusObserved && len(List(image, "repo_digests")) > 0 {
			return errors.New("unavailable digests")
		}
	}

	return nil
}

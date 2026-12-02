package infra

import (
	"encoding/json"
	"fmt"
	"regexp"
	"slices"
	"strconv"
	"sync"

	"google.golang.org/protobuf/types/known/wrapperspb"
)

var patterns sync.Map

func pattern(s string) *regexp.Regexp {
	if p, ok := patterns.Load(s); ok {
		return p.(*regexp.Regexp)
	}
	p := regexp.MustCompile(s)
	patterns.Store(s, p)
	return p
}
func keys(m map[string]any, allowed, required []string) error {
	for k := range m {
		if !slices.Contains(allowed, k) {
			return fmt.Errorf("unknown field %s", k)
		}
	}
	for _, k := range required {
		if _, ok := m[k]; !ok {
			return fmt.Errorf("missing field %s", k)
		}
	}
	return nil
}
func oneOf(v any, checks ...func(any) error) error {
	n := 0
	for _, f := range checks {
		if f(v) == nil {
			n++
		}
	}
	if n != 1 {
		return fmt.Errorf("value matches %d alternatives", n)
	}
	return nil
}
func Obj(m map[string]any, k string) map[string]any { return Map(m[k]) }
func Map(v any) map[string]any                      { m, _ := v.(map[string]any); return m }
func Text(m map[string]any, k string) string        { return stringValue(m[k]) }
func List(m map[string]any, k string) []any         { a, _ := m[k].([]any); return a }
func Uint(v any) (uint64, error) {
	switch n := v.(type) {
	case string:
		return strconv.ParseUint(n, 10, 64)
	case json.Number:
		return strconv.ParseUint(string(n), 10, 64)
	case uint64:
		return n, nil
	default:
		return 0, fmt.Errorf("expected unsigned integer")
	}
}
func Num(m map[string]any, k string) uint64 { return uintValue(m[k]) }
func uintValue(v any) uint64                { u, _ := Uint(v); return u }
func stringValue(v any) string              { s, _ := v.(string); return s }
func boolValue(v any) bool                  { b, _ := v.(bool); return b }
func nullableUint(v any) *wrapperspb.UInt64Value {
	u, err := Uint(v)
	if err != nil {
		return nil
	}
	return wrapperspb.UInt64(u)
}
func missing(v any) string {
	if v == nil {
		return "unknown"
	}
	return Text(Map(v), "missing")
}

// leaves walks ordered lists, retaining an explicit count for every parent.
func leaves(v any, path []string) []any {
	if len(path) == 0 {
		return []any{v}
	}
	switch path[0] {
	case "$count":
		a, _ := v.([]any)
		return []any{uint64(len(a))}
	case "*":
		out := []any{}
		a, _ := v.([]any)
		for _, item := range a {
			out = append(out, leaves(item, path[1:])...)
		}
		return out
	default:
		return leaves(Map(v)[path[0]], path[1:])
	}
}
func first(v any, path []string) any {
	a := leaves(v, path)
	if len(a) == 0 {
		return nil
	}
	return a[0]
}

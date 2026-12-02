//nolint:goconst // Published conformance fixtures intentionally spell out protocol literals.
package cl

import (
	"encoding/json"
	"testing"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/proto"
)

func readiness(t *testing.T) []map[string]any {
	t.Helper()

	var records []map[string]any
	readFixture(t, "testdata/readiness.json", &records)

	return records
}

func TestNativeReadiness(t *testing.T) {
	records := readiness(t)
	for _, r := range records {
		event := convertFixture(t, r)

		for _, vt := range []bool{false, true} {
			var (
				raw []byte
				err error
			)
			if vt {
				raw, err = event.MarshalVT()
			} else {
				raw, err = proto.Marshal(event)
			}

			require.NoError(t, err)

			var decoded xatu.DecoratedEvent
			if vt {
				err = decoded.UnmarshalVT(raw)
			} else {
				err = proto.Unmarshal(raw, &decoded)
			}

			require.NoError(t, err)
			require.True(t, proto.Equal(event, &decoded))
		}

		roundtrip, err := DecodeEvent(event)
		require.NoError(t, err)
		require.Equal(t, r, roundtrip)
	}

	result, err := CheckSequence(records)
	require.NoError(t, err)
	require.Zero(t, result)

	for i, j := 0, len(records)-1; i < j; i, j = i+1, j-1 {
		records[i], records[j] = records[j], records[i]
	}

	records = append(records, records[0])
	result, err = CheckSequence(records)
	require.NoError(t, err)
	require.Zero(t, result)
	// Late stages remain valid even if their original context/receipt/attempt was lost.
	result, err = CheckSequence([]map[string]any{readiness(t)[12]})
	require.NoError(t, err)
	require.Equal(t, Reconciliation{UnresolvedContexts: 1, UnresolvedStageReceipts: 1, UnresolvedStageAttempts: 1}, result)
}

func TestReadinessInvalidReferences(t *testing.T) {
	cases := map[string]func([]map[string]any){
		"stage outcome": func(r []map[string]any) { object(r[8], "data")["outcome"] = "valid" },
		"block DA":      func(r []map[string]any) { object(r[8], "data")["stage"] = "data_availability" },
		"UTC mismatch":  func(r []map[string]any) { r[12]["timestamp_unix_ns"] = "1" },
		"foreign clock": func(r []map[string]any) { object(object(r[12], "data"), "observed")["process_id"] = r[0]["process_id"] },
		"foreign reference": func(r []map[string]any) {
			object(object(r[12], "data"), "related_attempt")["process_id"] = r[0]["process_id"]
		},
		"undecoded":        func(r []map[string]any) { object(r[12], "data")["object"] = map[string]any{"missing": "not_decoded"} },
		"object conflict":  func(r []map[string]any) { object(object(r[12], "data"), "object")["slot"] = json.Number("84") },
		"receipt conflict": func(r []map[string]any) { object(object(r[12], "data"), "related_receipt")["id"] = "recv-0" },
		"error reason":     func(r []map[string]any) { object(r[13], "data")["reason"] = "none" },
		"message conflict": func(r []map[string]any) { object(object(r[12], "data"), "message")["gossip_id"] = "0xabab" },
		"stage reused":     func(r []map[string]any) { object(r[13], "data")["stage_id"] = object(r[12], "data")["stage_id"] },
		"unavailable hook": func(r []map[string]any) {
			coverage, ok := object(r[1], "data")["coverage"].([]any)
			require.True(t, ok)
			c, ok := coverage[1].(map[string]any)
			require.True(t, ok)

			object(object(c, "hooks"), "execution_validation")["status"] = "not_exposed"
		},
		"conflicting retry": func(r []map[string]any) { r[13]["event_seq"] = r[12]["event_seq"] },
	}
	for name, mutate := range cases {
		t.Run(name, func(t *testing.T) {
			records := readiness(t)
			mutate(records)
			_, err := CheckSequence(records)
			require.Error(t, err)
		})
	}
}

func TestNativeStageOutcomesAndMissingReferences(t *testing.T) {
	for _, pair := range [][2]string{{"valid", "none"}, {"invalid", "invalid_object"}, {"invalid", "invalid_block_hash"}, {"syncing", "none"}, {"accepted", "none"}, {"error", "rpc_error"}, {"error", "timeout"}, {"cancelled", "cancelled"}} {
		t.Run(pair[0]+pair[1], func(t *testing.T) {
			r := readiness(t)[13]
			d := object(r, "data")
			d["outcome"] = pair[0]
			d["reason"] = pair[1]
			d["related_receipt"] = map[string]any{"missing": "not_applicable"}
			d["related_attempt"] = map[string]any{"missing": "not_exposed"}
			object(d, "object")["builder_index"] = "18446744073709551615"
			event := convertFixture(t, r)
			out, err := DecodeEvent(event)
			require.NoError(t, err)
			require.Equal(t, r, out)
			result, err := CheckSequence([]map[string]any{r})
			require.NoError(t, err)
			require.Equal(t, Reconciliation{UnresolvedContexts: 1}, result)
		})
	}
}

func TestStageCanUseNewCompatibleContext(t *testing.T) {
	records := readiness(t)
	ctx := readiness(t)[1]
	ctx["context_id"] = "next-native-context"
	ctx["event_seq"] = json.Number("9999")
	records = append(records, ctx)
	records[12]["context_id"] = ctx["context_id"]
	result, err := CheckSequence(records)
	require.NoError(t, err)
	require.Zero(t, result)

	object(object(ctx, "data"), "chain")["genesis_time_unix_seconds"] = json.Number("1")
	_, err = CheckSequence(records)
	require.ErrorContains(t, err, "network conflict")
}

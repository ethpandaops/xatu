package clickhouse

import (
	"encoding/json"
	"os"
	"testing"

	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/reflect/protoregistry"
)

// Baseline captured from release/pq-devnet-1 after signed correction #1010 (8c57cf1b).
// Adding filters must never renumber existing fields, especially pagination.
func TestSourceTimeAPIBackwardCompatibility(t *testing.T) {
	type field struct {
		Number   int    `json:"number"`
		Kind     string `json:"kind"`
		List     bool   `json:"list"`
		Presence bool   `json:"presence"`
	}

	baseline := map[string]map[string]map[string]field{}

	bytes, err := os.ReadFile("testdata/source_time_api_baseline.json")
	if err != nil {
		t.Fatal(err)
	}

	if err = json.Unmarshal(bytes, &baseline); err != nil {
		t.Fatal(err)
	}

	for path, messages := range baseline {
		f, err := protoregistry.GlobalFiles.FindFileByPath(path)
		if err != nil {
			t.Fatal(err)
		}

		for name, fields := range messages {
			m := f.Messages().ByName(protoreflect.Name(name))
			if m == nil {
				t.Fatalf("removed message %s", name)
			}

			for name, old := range fields {
				d := m.Fields().ByName(protoreflect.Name(name))
				if d == nil {
					t.Fatalf("removed field %s.%s", m.FullName(), name)
				}

				if int(d.Number()) != old.Number || d.Kind().String() != old.Kind || d.IsList() != old.List || d.HasPresence() != old.Presence {
					t.Errorf("changed existing field %s.%s", m.FullName(), name)
				}
			}
		}
	}
}

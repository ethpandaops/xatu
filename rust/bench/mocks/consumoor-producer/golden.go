package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"math/rand"
	"os"
	"sort"
	"strings"
	"time"

	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

type goldenResult struct {
	Table   string           `json:"table"`
	Process bool             `json:"process"`
	Error   string           `json:"error,omitempty"`
	Message string           `json:"message,omitempty"`
	Rows    []map[string]any `json:"rows,omitempty"`
}

type goldenRecord struct {
	ID      int            `json:"id"`
	Name    int32          `json:"name"`
	Kind    string         `json:"kind"`
	Cleared string         `json:"cleared,omitempty"`
	Event   string         `json:"event"`
	Results []goldenResult `json:"results"`
}

func flattenGolden(r route.Route, ev *xatu.DecoratedEvent) (res goldenResult) {
	res.Table = r.TableName()
	res.Process = r.ShouldProcess(ev)
	if !res.Process {
		return res
	}

	defer func() {
		if p := recover(); p != nil {
			res.Error = "panic"
			res.Message = fmt.Sprint(p)
			res.Rows = nil
		}
	}()

	b := r.NewBatch()
	if err := b.FlattenTo(ev); err != nil {
		res.Error = "other"
		if errors.Is(err, route.ErrInvalidEvent) {
			res.Error = "invalid"
		}
		res.Message = err.Error()

		return res
	}

	s, ok := b.(route.Snapshotter)
	if !ok {
		res.Error = "nosnapshot"

		return res
	}

	res.Rows = s.Snapshot()
	for _, row := range res.Rows {
		delete(row, "updated_date_time")
	}

	return res
}

type fieldPath []protoreflect.FieldDescriptor

func (p fieldPath) String() string {
	parts := make([]string, len(p))
	for i, fd := range p {
		parts[i] = string(fd.Name())
	}

	return strings.Join(parts, ".")
}

func populatedPaths(m protoreflect.Message, prefix fieldPath, depth int, out *[]fieldPath) {
	if depth > 5 {
		return
	}

	m.Range(func(fd protoreflect.FieldDescriptor, v protoreflect.Value) bool {
		p := append(append(fieldPath{}, prefix...), fd)
		*out = append(*out, p)
		if !fd.IsList() && !fd.IsMap() && fd.Kind() == protoreflect.MessageKind {
			name := string(fd.Message().FullName())
			if !strings.HasPrefix(name, "google.protobuf.") {
				populatedPaths(v.Message(), p, depth+1, out)
			}
		}

		return true
	})
}

func clearPath(ev *xatu.DecoratedEvent, p fieldPath) *xatu.DecoratedEvent {
	c, _ := proto.Clone(ev).(*xatu.DecoratedEvent)
	m := c.ProtoReflect()
	for _, fd := range p[:len(p)-1] {
		m = m.Mutable(fd).Message()
	}
	m.Clear(p[len(p)-1])

	return c
}

func readFixtures(path string) []*xatu.DecoratedEvent {
	if path == "" {
		return nil
	}

	f, err := os.Open(path)
	if err != nil {
		panic(err)
	}
	defer f.Close()

	var out []*xatu.DecoratedEvent
	seen := map[string]bool{}
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 64<<20)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" || seen[line] {
			continue
		}
		seen[line] = true
		raw, err := base64.StdEncoding.DecodeString(line)
		if err != nil {
			panic(err)
		}
		ev := &xatu.DecoratedEvent{}
		if err := proto.Unmarshal(raw, ev); err != nil {
			panic(err)
		}
		out = append(out, ev)
	}

	return out
}

func runGolden(templates []*template, perEvent, mutations int, seed int64, fixtures, out string) {
	routes, err := all.All()
	if err != nil {
		panic(err)
	}

	byName := map[xatu.Event_Name][]route.Route{}
	for _, r := range routes {
		for _, n := range r.EventNames() {
			byName[n] = append(byName[n], r)
		}
	}
	for _, rs := range byName {
		sort.Slice(rs, func(i, j int) bool { return rs[i].TableName() < rs[j].TableName() })
	}

	w, err := os.Create(out)
	if err != nil {
		panic(err)
	}
	defer w.Close()

	bw := bufio.NewWriterSize(w, 1<<20)
	defer bw.Flush()

	enc := json.NewEncoder(bw)
	id := 0
	counts := map[string]int{}
	emit := func(kind, cleared string, name xatu.Event_Name, ev *xatu.DecoratedEvent) {
		raw, err := proto.MarshalOptions{Deterministic: true}.Marshal(ev)
		if err != nil {
			panic(err)
		}

		rec := goldenRecord{ID: id, Name: int32(name), Kind: kind, Cleared: cleared, Event: base64.StdEncoding.EncodeToString(raw)}
		for _, r := range byName[name] {
			rec.Results = append(rec.Results, flattenGolden(r, ev))
		}
		id++
		counts[kind]++
		if err := enc.Encode(rec); err != nil {
			panic(err)
		}
	}

	for _, ev := range readFixtures(fixtures) {
		emit("fixture", "", ev.GetEvent().GetName(), ev)
	}

	rng := rand.New(rand.NewSource(seed))
	f := &filler{rng: rand.New(rand.NewSource(seed + 1)), base: time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC)}
	for _, t := range templates {
		for i := 0; i < perEvent; i++ {
			ev := f.event(t)
			emit("random", "", t.name, ev)

			var paths []fieldPath
			m := ev.ProtoReflect()
			if t.payload != nil && m.Has(t.payload) {
				paths = append(paths, fieldPath{t.payload})
				populatedPaths(m.Get(t.payload).Message(), fieldPath{t.payload}, 0, &paths)
			}
			metaFd := m.Descriptor().Fields().ByName("meta")
			clientFd := metaFd.Message().Fields().ByName("client")
			client := m.Get(metaFd).Message().Get(clientFd).Message()
			if t.additional != nil && client.Has(t.additional) {
				base := fieldPath{metaFd, clientFd, t.additional}
				paths = append(paths, base)
				populatedPaths(client.Get(t.additional).Message(), base, 0, &paths)
			}
			paths = append(paths, fieldPath{metaFd}, fieldPath{m.Descriptor().Fields().ByName("event")})

			rng.Shuffle(len(paths), func(a, b int) { paths[a], paths[b] = paths[b], paths[a] })
			for j := 0; j < mutations && j < len(paths); j++ {
				emit("mutation", paths[j].String(), t.name, clearPath(ev, paths[j]))
			}
		}
	}

	fmt.Fprintf(os.Stderr, "golden: %v records=%d\n", counts, id)
}

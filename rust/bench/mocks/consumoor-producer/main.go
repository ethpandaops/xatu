// Command consumoor-producer fills Kafka with DecoratedEvents for consumoor benchmarks and equivalence checks.
package main

import (
	"context"
	"encoding/hex"
	"flag"
	"fmt"
	"math/rand"
	"os"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/twmb/franz-go/pkg/kgo"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

type template struct {
	name       xatu.Event_Name
	payload    protoreflect.FieldDescriptor
	additional protoreflect.FieldDescriptor
	table      string
}

var (
	numericHints = []string{
		"value", "amount", "balance", "gas", "fee", "price", "wei", "reward", "difficulty",
		"nonce", "size", "count", "number", "slot", "epoch", "index", "timestamp", "penalty",
		"head", "target", "source", "inclusion_delay", "inactivity", "total", "effective",
		"blob_gas", "excess", "limit", "used", "proposer", "weight", "score", "delay", "token",
	}
	hexHints = []string{
		"root", "hash", "address", "signature", "pubkey", "key", "bits", "graffiti", "data",
		"block", "parent", "state", "receipts", "logs", "bloom", "randao", "credentials",
		"commitment", "proof", "kzg", "input", "to", "from", "sender", "beacon",
	}
)

func contains(name string, hints []string) bool {
	return containsOne(name, hints) || containsOne(strings.TrimSuffix(name, "es"), hints) || containsOne(strings.TrimSuffix(name, "s"), hints)
}

func containsOne(name string, hints []string) bool {
	for _, h := range hints {
		if name == h || strings.HasPrefix(name, h+"_") || strings.HasSuffix(name, "_"+h) || strings.Contains(name, "_"+h+"_") {
			return true
		}
	}

	return false
}

type filler struct {
	rng  *rand.Rand
	base time.Time
}

func (f *filler) hexStr(n int) string {
	b := make([]byte, n)
	f.rng.Read(b)

	return "0x" + hex.EncodeToString(b)
}

func (f *filler) str(field string) string {
	field = strings.ToLower(field)
	switch {
	case field == "state_id":
		return []string{"head", "finalized", "justified"}[f.rng.Intn(3)]
	case field == "ip" || strings.HasSuffix(field, "_ip") || strings.Contains(field, "ip_address"):
		if f.rng.Intn(4) == 0 {
			return fmt.Sprintf("2001:db8::%x", f.rng.Intn(65535))
		}

		return fmt.Sprintf("%d.%d.%d.%d", 1+f.rng.Intn(222), f.rng.Intn(256), f.rng.Intn(256), 1+f.rng.Intn(254))
	case field == "chain_id":
		return fmt.Sprint(1 + f.rng.Intn(20_000))
	case strings.Contains(field, "peer_id") || field == "id" || strings.HasSuffix(field, "_id"):
		return fmt.Sprintf("16Uiu2HAm%040x", f.rng.Uint64())
	case field == "version" || strings.HasSuffix(field, "_version"):
		return fmt.Sprintf("Lighthouse/v%d.%d.%d-%07x/x86_64-linux", f.rng.Intn(6), f.rng.Intn(10), f.rng.Intn(10), f.rng.Intn(1<<28))
	case strings.Contains(field, "topic"):
		return "/eth2/" + f.hexStr(4)[2:] + "/beacon_attestation_" + fmt.Sprint(f.rng.Intn(64)) + "/ssz_snappy"
	case field == "graffiti":
		return f.hexStr(32)
	case strings.Contains(field, "signature"):
		return f.hexStr(96)
	case strings.Contains(field, "pubkey"):
		return f.hexStr(48)
	case strings.Contains(field, "address") || field == "to" || field == "from" || strings.HasSuffix(field, "_to") || strings.HasSuffix(field, "_from"):
		return f.hexStr(20)
	case contains(field, numericHints):
		return fmt.Sprint(f.rng.Int63n(30_000_000))
	case contains(field, hexHints):
		return f.hexStr(32)
	default:
		return fmt.Sprintf("v-%d", f.rng.Intn(1000))
	}
}

func (f *filler) scalar(fd protoreflect.FieldDescriptor, parent string) protoreflect.Value {
	name := string(fd.Name())
	if parent != "" && name == "value" {
		name = parent
	}

	switch fd.Kind() {
	case protoreflect.BoolKind:
		return protoreflect.ValueOfBool(f.rng.Intn(2) == 0)
	case protoreflect.EnumKind:
		vals := fd.Enum().Values()

		return protoreflect.ValueOfEnum(vals.Get(f.rng.Intn(vals.Len())).Number())
	case protoreflect.Int32Kind, protoreflect.Sint32Kind, protoreflect.Sfixed32Kind:
		return protoreflect.ValueOfInt32(int32(f.rng.Intn(1000)))
	case protoreflect.Uint32Kind, protoreflect.Fixed32Kind:
		return protoreflect.ValueOfUint32(uint32(f.rng.Intn(100_000)))
	case protoreflect.Int64Kind, protoreflect.Sint64Kind, protoreflect.Sfixed64Kind:
		return protoreflect.ValueOfInt64(f.rng.Int63n(20_000_000))
	case protoreflect.Uint64Kind, protoreflect.Fixed64Kind:
		return protoreflect.ValueOfUint64(uint64(f.rng.Int63n(20_000_000)))
	case protoreflect.FloatKind:
		return protoreflect.ValueOfFloat32(float32(f.rng.Intn(10000)) / 100)
	case protoreflect.DoubleKind:
		return protoreflect.ValueOfFloat64(float64(f.rng.Intn(100000)) / 1000)
	case protoreflect.StringKind:
		return protoreflect.ValueOfString(f.str(name))
	case protoreflect.BytesKind:
		b := make([]byte, 8+f.rng.Intn(24))
		f.rng.Read(b)

		return protoreflect.ValueOfBytes(b)
	default:
		return protoreflect.Value{}
	}
}

func (f *filler) fill(m protoreflect.Message, depth int, parent string) {
	desc := m.Descriptor()
	switch desc.FullName() {
	case "google.protobuf.Timestamp":
		t := f.base.Add(-time.Duration(f.rng.Intn(3600_000)) * time.Millisecond)
		m.Set(desc.Fields().ByName("seconds"), protoreflect.ValueOfInt64(t.Unix()))
		m.Set(desc.Fields().ByName("nanos"), protoreflect.ValueOfInt32(int32(t.Nanosecond()/1e6*1e6)))

		return
	case "google.protobuf.Duration":
		m.Set(desc.Fields().ByName("seconds"), protoreflect.ValueOfInt64(int64(f.rng.Intn(20))))

		return
	}

	if depth > 7 {
		return
	}

	chosen := map[protoreflect.FullName]protoreflect.FieldDescriptor{}
	for i := 0; i < desc.Oneofs().Len(); i++ {
		od := desc.Oneofs().Get(i)
		if od.IsSynthetic() {
			continue
		}

		chosen[od.FullName()] = od.Fields().Get(f.rng.Intn(od.Fields().Len()))
	}

	fields := desc.Fields()
	for i := 0; i < fields.Len(); i++ {
		fd := fields.Get(i)
		if od := fd.ContainingOneof(); od != nil && !od.IsSynthetic() && chosen[od.FullName()] != fd {
			continue
		}

		name := string(fd.Name())
		isWrapper := strings.HasPrefix(string(desc.FullName()), "google.protobuf.") && strings.HasSuffix(string(desc.FullName()), "Value")
		p := ""
		if isWrapper {
			p = parent
		}

		switch {
		case fd.IsMap():
			mp := m.Mutable(fd).Map()
			for j := 0; j < 1+f.rng.Intn(2); j++ {
				k := f.scalar(fd.MapKey(), name)
				if fd.MapValue().Kind() == protoreflect.MessageKind {
					v := mp.NewValue()
					f.fill(v.Message(), depth+1, name)
					mp.Set(k.MapKey(), v)
				} else {
					mp.Set(k.MapKey(), f.scalar(fd.MapValue(), name))
				}
			}
		case fd.IsList():
			l := m.Mutable(fd).List()
			n := 1 + f.rng.Intn(3)
			for j := 0; j < n; j++ {
				if fd.Kind() == protoreflect.MessageKind || fd.Kind() == protoreflect.GroupKind {
					v := l.NewElement()
					f.fill(v.Message(), depth+1, name)
					l.Append(v)
				} else {
					l.Append(f.scalar(fd, name))
				}
			}
		case fd.Kind() == protoreflect.MessageKind || fd.Kind() == protoreflect.GroupKind:
			v := m.NewField(fd)
			f.fill(v.Message(), depth+1, name)
			m.Set(fd, v)
		default:
			m.Set(fd, f.scalar(fd, p))
		}
	}
}

func (f *filler) meta(t *template) *xatu.Meta {
	client := &xatu.ClientMeta{
		Name:           fmt.Sprintf("sentry-%02d", f.rng.Intn(24)),
		Version:        "v1.2.3",
		Id:             fmt.Sprintf("%08x-0000-4000-8000-%012x", f.rng.Uint32(), f.rng.Int63n(1<<48)),
		Implementation: "Xatu",
		Os:             "linux",
		ClockDrift:     uint64(f.rng.Intn(50)),
		Labels:         map[string]string{"env": "bench", "region": fmt.Sprintf("r%d", f.rng.Intn(3))},
		Ethereum: &xatu.ClientMeta_Ethereum{
			Network: &xatu.ClientMeta_Ethereum_Network{Name: "mainnet", Id: 1},
			Consensus: &xatu.ClientMeta_Ethereum_Consensus{
				Implementation: "lighthouse",
				Version:        fmt.Sprintf("Lighthouse/v5.%d.%d-abcdef1/x86_64-linux", f.rng.Intn(4), f.rng.Intn(4)),
			},
			Execution: &xatu.ClientMeta_Ethereum_Execution{
				Implementation: "geth",
				Version:        "1.14.0",
				VersionMajor:   "1",
				VersionMinor:   "14",
				VersionPatch:   "0",
				ForkId:         &xatu.ForkID{Hash: "0x9f3d2254", Next: "0"},
			},
		},
	}

	if f.rng.Intn(5) > 0 {
		client.ClockDriftMs = wrapperspb.Int64(int64(f.rng.Intn(4001) - 2000))
	}

	if t.additional != nil {
		cm := client.ProtoReflect()
		v := cm.NewField(t.additional)
		f.fill(v.Message(), 1, string(t.additional.Name()))
		cm.Set(t.additional, v)
	}

	ip := fmt.Sprintf("%d.%d.%d.%d", 1+f.rng.Intn(222), f.rng.Intn(256), f.rng.Intn(256), 1+f.rng.Intn(254))
	if f.rng.Intn(10) == 0 {
		ip = ""
	}

	return &xatu.Meta{
		Client: client,
		Server: &xatu.ServerMeta{
			Event: &xatu.ServerMeta_Event{ReceivedDateTime: timestamppb.New(f.base)},
			Client: &xatu.ServerMeta_Client{
				IP: ip,
				Geo: &xatu.ServerMeta_Geo{
					City:                         "Berlin",
					Country:                      "Germany",
					CountryCode:                  "DE",
					ContinentCode:                "EU",
					Latitude:                     52.52,
					Longitude:                    13.405,
					AutonomousSystemNumber:       uint32(f.rng.Intn(60000)),
					AutonomousSystemOrganization: "Bench AS",
				},
			},
		},
	}
}

func (f *filler) event(t *template) *xatu.DecoratedEvent {
	ev := &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:     t.name,
			DateTime: timestamppb.New(f.base.Add(-time.Duration(f.rng.Intn(5000)) * time.Millisecond)),
			Id:       fmt.Sprintf("%08x-%04x-4%03x-8%03x-%012x", f.rng.Uint32(), f.rng.Intn(65536), f.rng.Intn(4096), f.rng.Intn(4096), f.rng.Int63n(1<<48)),
		},
		Meta: f.meta(t),
	}

	if t.payload != nil {
		m := ev.ProtoReflect()
		v := m.NewField(t.payload)
		f.fill(v.Message(), 1, string(t.payload.Name()))
		m.Set(t.payload, v)
	}

	return ev
}

func similarity(eventName, field string) int {
	e := strings.ToLower(eventName)
	fn := strings.ToLower(field)

	if strings.HasSuffix(e, fn) {
		return 1000 + len(fn)
	}

	if strings.Contains(e, fn) {
		return 500 + len(fn)
	}

	score := 0
	for _, part := range strings.Split(fn, "_") {
		if strings.Contains(e, part) {
			score += len(part)
		}
	}

	return score
}

func rowsFor(r route.Route, ev *xatu.DecoratedEvent) (n int) {
	defer func() {
		if recover() != nil {
			n = 0
		}
	}()

	if !r.ShouldProcess(ev) {
		return 0
	}

	b := r.NewBatch()
	if err := b.FlattenTo(ev); err != nil {
		return 0
	}

	return b.Rows()
}

func nonEmpty(r route.Route, ev *xatu.DecoratedEvent) (n int) {
	defer func() {
		if recover() != nil {
			n = -1
		}
	}()

	b := r.NewBatch()
	if err := b.FlattenTo(ev); err != nil {
		return -1
	}

	s, ok := b.(route.Snapshotter)
	if !ok {
		return 0
	}

	for _, row := range s.Snapshot() {
		for _, v := range row {
			switch x := v.(type) {
			case nil:
			case string:
				if x != "" && strings.Trim(x, "\x00") != "" {
					n++
				}
			case int64:
				if x != 0 {
					n++
				}
			default:
				if fmt.Sprint(x) != "0" && fmt.Sprint(x) != "false" && fmt.Sprint(x) != "[]" && fmt.Sprint(x) != "map[]" {
					n++
				}
			}
		}
	}

	return n
}

func buildTemplates(seed int64, only *regexp.Regexp) []*template {
	routes, err := all.All()
	if err != nil {
		panic(err)
	}

	f := &filler{rng: rand.New(rand.NewSource(seed)), base: time.Now()}
	dataFields := (&xatu.DecoratedEvent{}).ProtoReflect().Descriptor().Oneofs().ByName("data").Fields()
	addFields := (&xatu.ClientMeta{}).ProtoReflect().Descriptor().Oneofs().ByName("AdditionalData").Fields()

	out := []*template{}
	for _, r := range routes {
		if only != nil && !only.MatchString(r.TableName()) {
			continue
		}
		for _, name := range r.EventNames() {
			t := &template{name: name, table: r.TableName()}

			type cand struct {
				fd    protoreflect.FieldDescriptor
				score int
			}

			var payloads []cand
			for pass := 0; pass < 2 && len(payloads) == 0; pass++ {
				for i := 0; i < dataFields.Len(); i++ {
					fd := dataFields.Get(i)
					if fd.Kind() != protoreflect.MessageKind {
						continue
					}
					t.payload = fd
					var adds []protoreflect.FieldDescriptor
					if pass == 0 {
						adds = []protoreflect.FieldDescriptor{addFields.ByName(fd.Name())}
					} else {
						for j := 0; j < addFields.Len(); j++ {
							if addFields.Get(j).Kind() == protoreflect.MessageKind {
								adds = append(adds, addFields.Get(j))
							}
						}
					}
					ok := false
					for _, add := range adds {
						t.additional = add
						for attempt := 0; attempt < 6 && !ok; attempt++ {
							ok = rowsFor(r, f.event(t)) > 0
						}
						if ok {
							break
						}
					}
					if ok {
						payloads = append(payloads, cand{fd, similarity(name.String(), string(fd.Name()))})
					}
				}
			}

			t.payload = nil
			if len(payloads) > 0 {
				sort.Slice(payloads, func(i, j int) bool { return payloads[i].score > payloads[j].score })
				t.payload = payloads[0].fd
			}

			if t.payload == nil {
				fmt.Fprintf(os.Stderr, "no payload found for %s -> %s\n", name, r.TableName())

				continue
			}

			best, bestScore := protoreflect.FieldDescriptor(nil), -1
			for i := 0; i < addFields.Len(); i++ {
				fd := addFields.Get(i)
				if fd.Kind() != protoreflect.MessageKind {
					continue
				}
				t.additional = fd
				score := 0
				for attempt := 0; attempt < 3; attempt++ {
					score += nonEmpty(r, f.event(t))
				}
				score = score*10 + similarity(string(t.payload.Name()), string(fd.Name()))
				if string(fd.Name()) == string(t.payload.Name()) {
					score += 5
				}
				if score > bestScore {
					best, bestScore = fd, score
				}
			}

			t.additional = best
			out = append(out, t)
		}
	}

	return out
}

var benchWeights = map[xatu.Event_Name]int{
	xatu.Event_BEACON_API_ETH_V1_EVENTS_ATTESTATION_V2:            40,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2:                   4,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_BLOCK_V2:                  4,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_BLOCK_GOSSIP:              4,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_CONTRIBUTION_AND_PROOF_V2: 10,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_DATA_COLUMN_SIDECAR:       12,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_BLOB_SIDECAR:              4,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_CHAIN_REORG_V2:            1,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_FINALIZED_CHECKPOINT_V2:   1,
	xatu.Event_BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT_V2:         1,
	xatu.Event_BEACON_API_ETH_V1_VALIDATOR_ATTESTATION_DATA:       8,
	xatu.Event_BEACON_API_ETH_V1_BEACON_COMMITTEE:                 4,
	xatu.Event_BEACON_API_ETH_V2_BEACON_BLOCK_V2:                  2,
	xatu.Event_BEACON_API_ETH_V1_PROPOSER_DUTY:                    5,
}

func topicFor(prefix string, name xatu.Event_Name, single bool) string {
	if single {
		return prefix
	}

	return prefix + strings.ReplaceAll(strings.ToLower(name.String()), "_", "-")
}

func main() {
	brokers := flag.String("brokers", "localhost:9092", "kafka brokers")
	mode := flag.String("mode", "equiv", "equiv (every route), bench (weighted sentry events), golden (Go FlattenTo snapshots to a file), reset (recreate bench topics, drop groups), encode (bench corpus to a file), replay (produce a corpus file), backlog (print records in the bench topics), block (hold every partition of the per-topic groups until SIGTERM; SIGUSR1 first commits the end offsets), rate (produce a corpus file at a fixed rate) or lag (print the per-topic groups' total lag)")
	topic := flag.String("topic", "bench-consumoor-equiv", "topic (equiv) or topic prefix (bench)")
	encoding := flag.String("encoding", "json", "json or protobuf")
	perEvent := flag.Int("per-event", 20, "events per event name in equiv mode")
	count := flag.Int("count", 1_000_000, "total events in bench mode")
	seed := flag.Int64("seed", 42, "random seed")
	workers := flag.Int("workers", 4, "encoding workers in bench mode")
	list := flag.Bool("list", false, "print the event templates and exit")
	tables := flag.String("tables", "", "regexp restricting the routes (by table name)")
	mutations := flag.Int("mutations", 12, "field-clearing variants per random event in golden mode")
	fixtures := flag.String("fixtures", "", "file of base64 protobuf events (Go test fixtures) for golden mode")
	out := flag.String("out", "golden.jsonl", "output file in golden and encode modes")
	in := flag.String("in", "", "corpus file to produce in replay mode")
	groupPrefix := flag.String("group-prefix", "bench-consumoor", "consumer groups deleted in reset mode")
	partitions := flag.Int("partitions", 4, "partitions per bench topic in reset mode")
	uniform := flag.Bool("uniform", false, "bench and encode modes spread events evenly over the event names instead of by benchWeights")
	rate := flag.Float64("rate", 1000, "events per second in rate mode")
	seconds := flag.Float64("seconds", 60, "duration of rate mode")
	state := flag.String("state", "corpus.pos", "file keeping the corpus position between rate-mode runs")
	trim := flag.Bool("trim", false, "lag mode also deletes records below each group's committed offset")
	allNames := flag.Bool("all-names", false, "bench and encode modes use every event name matching -tables, evenly, instead of benchWeights")
	keepTopics := flag.Bool("keep-topics", false, "reset mode only drops the consumer groups")
	weights := flag.String("weights", "", "comma separated EVENT_NAME=weight pairs replacing the bench and encode mix")
	flag.Parse()

	if *weights != "" {
		benchWeights = map[xatu.Event_Name]int{}
		for _, pair := range strings.Split(*weights, ",") {
			name, w, _ := strings.Cut(pair, "=")
			v, ok := xatu.Event_Name_value[strings.TrimSpace(name)]
			n, err := strconv.Atoi(w)
			if !ok || err != nil {
				panic("bad weight " + pair)
			}
			benchWeights[xatu.Event_Name(v)] = n
		}
	}

	newClient := func() *kgo.Client {
		cl, err := kgo.NewClient(
			kgo.SeedBrokers(strings.Split(*brokers, ",")...),
			kgo.ProducerBatchMaxBytes(1_000_000),
			kgo.ProducerLinger(20*time.Millisecond),
			kgo.ProducerBatchCompression(kgo.SnappyCompression()),
			kgo.MaxBufferedBytes(128<<20),
			kgo.AllowAutoTopicCreation(),
		)
		if err != nil {
			panic(err)
		}

		return cl
	}

	switch *mode {
	case "reset":
		cl := newClient()
		defer cl.Close()
		var names []xatu.Event_Name
		if *allNames {
			var only *regexp.Regexp
			if *tables != "" {
				only = regexp.MustCompile(*tables)
			}
			seen := map[xatu.Event_Name]bool{}
			for _, t := range buildTemplates(*seed, only) {
				if !seen[t.name] {
					seen[t.name] = true
					names = append(names, t.name)
				}
			}
		}
		runReset(cl, *topic, *groupPrefix, int32(*partitions), *keepTopics, names)

		return
	case "replay":
		cl := newClient()
		defer cl.Close()
		runReplay(cl, *in)

		return
	case "rate":
		cl := newClient()
		defer cl.Close()
		runRate(cl, *in, *state, *rate, *seconds)

		return
	case "lag":
		cl := newClient()
		defer cl.Close()
		runLag(cl, *topic, *groupPrefix, *trim)

		return
	case "backlog":
		cl := newClient()
		defer cl.Close()
		runBacklog(cl, *topic)

		return
	case "block":
		runBlock(strings.Split(*brokers, ","), *topic, *groupPrefix)

		return
	}

	var only *regexp.Regexp
	if *tables != "" {
		only = regexp.MustCompile(*tables)
	}

	templates := buildTemplates(*seed, only)
	if *list {
		for _, t := range templates {
			add := ""
			if t.additional != nil {
				add = string(t.additional.Name())
			}
			fmt.Printf("%s\t%s\t%s\t%s\n", t.table, t.name, t.payload.Name(), add)
		}

		return
	}

	if *mode == "golden" {
		runGolden(templates, *perEvent, *mutations, *seed, *fixtures, *out)

		return
	}

	cl := newClient()
	defer cl.Close()

	marshal := func(ev *xatu.DecoratedEvent) []byte {
		var (
			b   []byte
			err error
		)
		if *encoding == "protobuf" {
			b, err = proto.Marshal(ev)
		} else {
			b, err = protojson.Marshal(ev)
		}
		if err != nil {
			panic(err)
		}

		return b
	}

	if *mode == "encode" {
		runEncode(templates, *topic, *out, *count, *workers, *seed, *uniform, *allNames, marshal)

		return
	}

	ctx := context.Background()
	var produced, failed atomic.Int64
	start := time.Now()

	var plan []*template
	switch *mode {
	case "equiv":
		for _, t := range templates {
			for i := 0; i < *perEvent; i++ {
				plan = append(plan, t)
			}
		}
	case "bench":
		plan = benchPlan(templates, *count, *seed, *uniform, *allNames)
	default:
		panic("unknown mode " + *mode)
	}

	var wg sync.WaitGroup
	chunk := (len(plan) + *workers - 1) / *workers
	for w := 0; w < *workers; w++ {
		lo, hi := w*chunk, min((w+1)*chunk, len(plan))
		if lo >= hi {
			continue
		}
		wg.Add(1)
		go func(w, lo, hi int) {
			defer wg.Done()
			f := &filler{rng: rand.New(rand.NewSource(*seed + int64(w) + 1)), base: time.Now()}
			for _, t := range plan[lo:hi] {
				rec := &kgo.Record{Topic: topicFor(*topic, t.name, *mode == "equiv"), Value: marshal(f.event(t))}
				cl.Produce(ctx, rec, func(_ *kgo.Record, err error) {
					if err != nil {
						failed.Add(1)
					} else {
						produced.Add(1)
					}
				})
			}
		}(w, lo, hi)
	}
	wg.Wait()
	if err := cl.Flush(ctx); err != nil {
		panic(err)
	}

	fmt.Printf("{\"produced\":%d,\"failed\":%d,\"templates\":%d,\"seconds\":%.1f}\n", produced.Load(), failed.Load(), len(templates), time.Since(start).Seconds())
}

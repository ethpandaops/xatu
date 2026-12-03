// Command hermes-corpus generates and replays Hermes trace events for the cl-mimicry benchmark.
//
//	hermes-corpus gen -out corpus.ndjson -committees committees.json [-mode mainnet|production|coverage]
//	hermes-corpus replay -addr 127.0.0.1:9600 -in corpus.ndjson [-rate N] [-duration D] [-retime]
//	hermes-corpus capture -addr 127.0.0.1:18090 -out events.ndjson
package main

import (
	"bufio"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"math/rand/v2"
	"os"
	"time"

	"github.com/libp2p/go-libp2p/core/crypto"
	"github.com/libp2p/go-libp2p/core/peer"

	"github.com/ethpandaops/xatu/pkg/clmimicry"
)

const (
	mainnetGenesis = 1606824023
	timeLayout     = "2006-01-02T15:04:05.000000000Z"
	forkDigest     = "ba7e7c1d"
)

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintln(os.Stderr, "usage: hermes-corpus gen|replay|capture [flags]")
		os.Exit(2)
	}

	var err error

	switch os.Args[1] {
	case "gen":
		err = gen(os.Args[2:])
	case "replay":
		err = replay(os.Args[2:])
	case "capture":
		err = capture(os.Args[2:])
	default:
		err = fmt.Errorf("unknown command %q", os.Args[1])
	}

	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

type line struct {
	Timestamp   string `json:"Timestamp"`
	Type        string `json:"Type"`
	Topic       string `json:"Topic,omitempty"`
	PeerID      string `json:"PeerID"`
	PayloadType string `json:"PayloadType,omitempty"`
	Data        any    `json:"Data,omitempty"`
}

type sszData struct {
	clmimicry.TraceEventPayloadMetaData
	SSZ []byte `json:"SSZ"`
}

type generator struct {
	b         *builder
	r         *rand.Rand
	w         *bufio.Writer
	local     string
	peers     []string
	count     int
	committee map[uint64][][]uint64
	ihaveIDs  int
}

func tv(kind string, v any) [2]any { return [2]any{kind, v} }

func (g *generator) emit(ts time.Time, typ, topic, payloadType string, data any) {
	l := line{Timestamp: ts.UTC().Format(timeLayout), Type: typ, Topic: topic, PeerID: g.local, PayloadType: payloadType, Data: data}

	out, err := json.Marshal(l)
	if err != nil {
		panic(err)
	}

	_, _ = g.w.Write(out)
	_ = g.w.WriteByte('\n')
	g.count++
}

func (g *generator) peer() string { return g.peers[g.r.IntN(len(g.peers))] }

func (g *generator) msgID() string { return hex.EncodeToString(g.b.bytes(20)) }

func topic(name string) string { return "/eth2/" + forkDigest + "/" + name + "/ssz_snappy" }

func (g *generator) meta(t string, size int) clmimicry.TraceEventPayloadMetaData {
	return clmimicry.TraceEventPayloadMetaData{PeerID: g.peer(), Topic: t, Seq: g.b.bytes(8), MsgID: g.msgID(), MsgSize: size}
}

type sszMarshaler interface {
	MarshalSSZ() ([]byte, error)
}

func (g *generator) gossip(ts time.Time, t, payloadType string, msg sszMarshaler) {
	raw, err := msg.MarshalSSZ()
	if err != nil {
		panic(fmt.Sprintf("%s: %v", payloadType, err))
	}

	g.emit(ts, "HANDLE_MESSAGE", t, payloadType, sszData{TraceEventPayloadMetaData: g.meta(t, len(raw)), SSZ: raw})

	if g.r.IntN(2) == 0 {
		g.deliver(ts.Add(time.Millisecond), t)
	}
}

func (g *generator) messageMap(t string) map[string]any {
	return map[string]any{
		"PeerID":  tv("peer.ID", g.peer()),
		"Topic":   tv("string", t),
		"MsgID":   tv("string", g.msgID()),
		"Local":   tv("bool", g.r.IntN(10) == 0),
		"MsgSize": tv("int", 100+g.r.IntN(5000)),
		"Seq":     tv("string", hex.EncodeToString(g.b.bytes(8))),
	}
}

func (g *generator) deliver(ts time.Time, t string) {
	g.emit(ts, "DELIVER_MESSAGE", t, "map", g.messageMap(t))
}

func (g *generator) duplicate(ts time.Time, t string) {
	g.emit(ts, "DUPLICATE_MESSAGE", t, "map", g.messageMap(t))
}

var gossipTopics = []string{"beacon_block", "beacon_aggregate_and_proof", "voluntary_exit", "sync_committee_contribution_and_proof"}

func (g *generator) randomTopic() string {
	switch g.r.IntN(3) {
	case 0:
		return topic(fmt.Sprintf("beacon_attestation_%d", g.r.IntN(64)))
	case 1:
		return topic(fmt.Sprintf("data_column_sidecar_%d", g.r.IntN(128)))
	default:
		return topic(gossipTopics[g.r.IntN(len(gossipTopics))])
	}
}

func (g *generator) ids(n int) []string {
	out := make([]string, n)
	for i := range out {
		out[i] = g.msgID()
	}

	return out
}

func (g *generator) rpcMeta() *clmimicry.RpcMeta {
	pid, _ := peer.Decode(g.peer())
	m := &clmimicry.RpcMeta{PeerID: pid, Control: &clmimicry.RpcMetaControl{}}

	if g.r.IntN(10) < 7 {
		for range 1 + g.r.IntN(3) {
			m.Control.IHave = append(m.Control.IHave, clmimicry.RpcControlIHave{TopicID: g.randomTopic(), MsgIDs: g.ids(1 + g.r.IntN(g.ihaveIDs))})
		}
	}

	if g.r.IntN(100) < 15 {
		m.Control.IWant = append(m.Control.IWant, clmimicry.RpcControlIWant{MsgIDs: g.ids(1 + g.r.IntN(5))})
	}

	if g.r.IntN(100) < 30 {
		m.Control.Idontwant = append(m.Control.Idontwant, clmimicry.RpcControlIdontWant{MsgIDs: g.ids(1 + g.r.IntN(3))})
	}

	if g.r.IntN(100) < 5 {
		m.Control.Graft = append(m.Control.Graft, clmimicry.RpcControlGraft{TopicID: g.randomTopic()})
	}

	if g.r.IntN(100) < 5 {
		prune := clmimicry.RpcControlPrune{TopicID: g.randomTopic()}
		for range g.r.IntN(3) {
			p, _ := peer.Decode(g.peer())
			prune.PeerIDs = append(prune.PeerIDs, p)
		}

		m.Control.Prune = append(m.Control.Prune, prune)
	}

	if g.r.IntN(100) < 3 {
		yes := true
		m.Subscriptions = append(m.Subscriptions,
			clmimicry.RpcMetaSub{Subscribe: true, TopicID: g.randomTopic()},
			clmimicry.RpcMetaSub{Subscribe: false, TopicID: g.randomTopic(), RequestsPartial: &yes, SupportsSendingPartial: &yes},
		)
	}

	if g.r.IntN(100) < 40 {
		for range 1 + g.r.IntN(3) {
			m.Messages = append(m.Messages, clmimicry.RpcMetaMsg{MsgID: g.msgID(), Topic: g.randomTopic()})
		}
	}

	return m
}

func (g *generator) rpc(ts time.Time) {
	typ := "RECV_RPC"
	if g.r.IntN(3) == 0 {
		typ = "SEND_RPC"
	}

	g.emit(ts, typ, "", "RpcMeta", g.rpcMeta())
}

func (g *generator) connection(ts time.Time, typ string) {
	g.emit(ts, typ, "", "Connection", map[string]any{
		"RemotePeer":   g.peer(),
		"RemoteMaddrs": fmt.Sprintf("/ip4/10.%d.%d.%d/tcp/9000", g.r.IntN(256), g.r.IntN(256), g.r.IntN(256)),
		"AgentVersion": "Lighthouse/v8.0.1-e3ee7fe/x86_64-linux",
		"Direction":    []string{"inbound", "outbound"}[g.r.IntN(2)],
		"Opened":       ts.Add(-time.Duration(g.r.IntN(3600)) * time.Second).UTC().Format(time.RFC3339Nano),
		"Limited":      g.r.IntN(5) == 0,
	})
}

func (g *generator) status(withEarliest bool) map[string]any {
	m := map[string]any{
		"ForkDigest":     tv("string", forkDigest),
		"HeadRoot":       tv("string", hex.EncodeToString(g.b.bytes(32))),
		"HeadSlot":       tv("primitives.Slot", g.r.Uint64N(14_000_000)),
		"FinalizedRoot":  tv("string", hex.EncodeToString(g.b.bytes(32))),
		"FinalizedEpoch": tv("primitives.Epoch", g.r.Uint64N(400_000)),
	}
	if withEarliest {
		m["EarliestAvailableSlot"] = tv("primitives.Slot", g.r.Uint64N(14_000_000))
	}

	return m
}

func (g *generator) reqResp(ts time.Time) {
	switch g.r.IntN(5) {
	case 0, 1:
		m := map[string]any{
			"PeerID":            tv("peer.ID", g.peer()),
			"ProtocolID":        tv("protocol.ID", "/eth2/beacon_chain/req/metadata/3/ssz_snappy"),
			"LatencyS":          tv("float64", g.r.Float64()),
			"Error":             tv("nil", nil),
			"SeqNumber":         tv("uint64", g.r.Uint64N(1000)),
			"Attnets":           tv("string", hex.EncodeToString(g.b.bytes(8))),
			"Syncnets":          tv("string", hex.EncodeToString(g.b.bytes(1))),
			"CustodyGroupCount": tv("uint64", uint64(4+g.r.IntN(124))),
		}
		g.emit(ts, "HANDLE_METADATA", "", "map", m)
	case 2, 3:
		m := map[string]any{
			"PeerID":     tv("peer.ID", g.peer()),
			"ProtocolID": tv("protocol.ID", "/eth2/beacon_chain/req/status/2/ssz_snappy"),
			"LatencyS":   tv("float64", g.r.Float64()),
			"Error":      tv("nil", nil),
			"Request":    tv("map", g.status(true)),
			"Response":   tv("map", g.status(true)),
		}
		g.emit(ts, "HANDLE_STATUS", "", "map", m)
	default:
		g.emit(ts, "REQUEST_GOODBYE", "", "map", map[string]any{
			"Code":   tv("uint64", uint64(129)),
			"Reason": tv("string", "client has too many peers"),
			"Agent":  tv("string", "teku/v25.9.0"),
		})
	}
}

func (g *generator) heartbeat(ts time.Time) {
	g.emit(ts, "SYNTHETIC_HEARTBEAT", "", "Heartbeat", map[string]any{
		"RemotePeer":      g.peer(),
		"RemoteMaddrs":    "/ip4/192.168.1.10/tcp/9000",
		"LatencyMs":       int64(g.r.IntN(400)),
		"AgentVersion":    "prysm/v7.2.0",
		"Direction":       uint32(g.r.IntN(3)),
		"Protocols":       []string{"/meshsub/1.2.0", "/ipfs/id/1.0.0"},
		"ConnectionAgeNs": int64(g.r.Uint64N(1 << 40)),
	})
}

func (g *generator) identify(ts time.Time) {
	g.emit(ts, "IDENTIFY", "", "Identify", map[string]any{
		"RemotePeer": g.peer(), "Success": true, "Error": "", "AgentVersion": "nimbus", "ProtocolVersion": "eth2/1.0.0",
		"Protocols": []string{"/meshsub/1.2.0"}, "ListenAddrs": []string{"/ip4/1.2.3.4/tcp/9000"}, "ObservedAddr": "/ip4/5.6.7.8/tcp/1234",
		"Transport": "tcp", "Security": "noise", "Muxer": "yamux", "Direction": "outbound", "RemoteMultiaddr": "/ip4/1.2.3.4/tcp/9000",
	})
}

func (g *generator) meshEvent(ts time.Time) {
	t := g.randomTopic()

	switch g.r.IntN(4) {
	case 0:
		g.emit(ts, "JOIN", "", "map", map[string]any{"Topic": tv("string", t)})
	case 1:
		g.emit(ts, "LEAVE", "", "map", map[string]any{"Topic": tv("string", t)})
	case 2:
		g.emit(ts, "GRAFT", "", "map", map[string]any{"PeerID": tv("peer.ID", g.peer()), "Topic": tv("string", t)})
	default:
		g.emit(ts, "PRUNE", "", "map", map[string]any{"PeerID": tv("peer.ID", g.peer()), "Topic": tv("string", t)})
	}
}

type mix struct {
	attestations int
	aggregates   int
	columns      int
	blobs        int
	rpc          int
	duplicates   int
	misc         int
}

func (g *generator) slot(slot uint64, m mix) {
	start := time.Unix(mainnetGenesis+int64(slot)*12, 0)
	at := func(fromMs, toMs int) time.Time {
		return start.Add(time.Duration(fromMs+g.r.IntN(toMs-fromMs)) * time.Millisecond)
	}

	proposer := g.r.Uint64N(1_000_000)
	block := g.b.fuluBlock(blockShape{slot: slot, proposer: proposer, txs: 150, blobs: m.blobs})
	g.gossip(at(800, 2500), topic("beacon_block"), "FuluBlock", block)

	root, _ := block.Block.HashTreeRoot()
	header := g.b.blockHeaderFor(slot, proposer)

	for i := range m.columns {
		g.gossip(at(1500, 4000), topic(fmt.Sprintf("data_column_sidecar_%d", i%128)), "DataColumnSidecar", g.b.dataColumnSidecar(uint64(i%128), header, m.blobs))
	}

	committees := g.committees(slot)
	for range m.attestations {
		c := g.r.IntN(len(committees))
		members := committees[c]
		att := g.b.singleAttestation(slot, uint64(c), members[g.r.IntN(len(members))], root[:])
		g.gossip(at(4000, 8000), topic(fmt.Sprintf("beacon_attestation_%d", g.r.IntN(64))), "SingleAttestation", att)
	}

	for range m.aggregates {
		g.gossip(at(8000, 10000), topic("beacon_aggregate_and_proof"), "SignedAggregateAttestationAndProofElectra", g.b.aggregateElectra(slot, root[:]))
	}

	for range m.rpc {
		g.rpc(at(0, 12000))
	}

	for range m.duplicates {
		g.duplicate(at(0, 12000), g.randomTopic())
	}

	for range m.misc {
		ts := at(0, 12000)

		switch g.r.IntN(7) {
		case 0:
			g.connection(ts, "CONNECTED")
		case 1:
			g.connection(ts, "DISCONNECTED")
		case 2, 3:
			g.reqResp(ts)
		case 4:
			g.heartbeat(ts)
		case 5:
			g.identify(ts)
		default:
			g.meshEvent(ts)
		}
	}
}

func (g *generator) committees(slot uint64) [][]uint64 {
	if c, ok := g.committee[slot]; ok {
		return c
	}

	out := make([][]uint64, 64)
	for i := range out {
		out[i] = make([]uint64, 480)
		for j := range out[i] {
			out[i][j] = g.r.Uint64N(1_000_000)
		}
	}

	g.committee[slot] = out

	return out
}

func (g *generator) writeCommittees(path string) error {
	type committee struct {
		Index      string   `json:"index"`
		Slot       string   `json:"slot"`
		Validators []string `json:"validators"`
	}

	var data []committee

	for slot, cs := range g.committee {
		for i, members := range cs {
			c := committee{Index: fmt.Sprint(i), Slot: fmt.Sprint(slot)}
			for _, v := range members {
				c.Validators = append(c.Validators, fmt.Sprint(v))
			}

			data = append(data, c)
		}
	}

	raw, err := json.Marshal(map[string]any{"execution_optimistic": false, "finalized": false, "data": data})
	if err != nil {
		return err
	}

	return os.WriteFile(path, raw, 0o644)
}

func newPeers(r *rand.Rand, n int) []string {
	out := make([]string, n)

	for i := range out {
		priv, _, err := crypto.GenerateSecp256k1Key(randReader{r})
		if err != nil {
			panic(err)
		}

		id, err := peer.IDFromPrivateKey(priv)
		if err != nil {
			panic(err)
		}

		out[i] = id.String()
	}

	return out
}

type randReader struct{ r *rand.Rand }

func (rr randReader) Read(p []byte) (int, error) {
	for i := range p {
		p[i] = byte(rr.r.UintN(256))
	}

	return len(p), nil
}

func gen(args []string) error {
	fs := flag.NewFlagSet("gen", flag.ExitOnError)
	out := fs.String("out", "corpus.ndjson", "output NDJSON file")
	committeesOut := fs.String("committees", "committees.json", "beacon committees output (beacon API format)")
	mode := fs.String("mode", "mainnet", "mainnet (realistic mix), production (busiest production pod mix) or coverage (every payload type)")
	slots := fs.Int("slots", 8, "slots of mainnet traffic to generate")
	startSlot := fs.Uint64("start-slot", 0, "first slot (default: current mainnet slot)")
	seed := fs.Uint64("seed", 1, "random seed")
	attestations := fs.Int("attestations", 1500, "single attestations per slot")
	rpc := fs.Int("rpc", 2500, "RPC trace events per slot")
	_ = fs.Parse(args)

	r := rand.New(rand.NewPCG(*seed, *seed^0x9e3779b97f4a7c15))

	f, err := os.Create(*out)
	if err != nil {
		return err
	}
	defer f.Close()

	g := &generator{b: &builder{r: r}, r: r, w: bufio.NewWriterSize(f, 1<<20), committee: map[uint64][][]uint64{}, ihaveIDs: 10}
	g.peers = newPeers(r, 200)
	g.local = g.peers[0]

	first := *startSlot
	if first == 0 {
		first = uint64((time.Now().Unix() - mainnetGenesis) / 12)
	}

	m := mix{attestations: *attestations, aggregates: 64, columns: 128, blobs: 6, rpc: *rpc, duplicates: 800, misc: 60}

	switch *mode {
	case "mainnet":
		for s := range *slots {
			g.slot(first+uint64(s), m)
		}
	case "production":
		g.ihaveIDs = productionIHaveIDs
		for s := range *slots {
			g.productionSlot(first + uint64(s))
		}
	case "coverage":
		m = mix{attestations: 40, aggregates: 8, columns: 8, blobs: 2, rpc: 300, duplicates: 20, misc: 120}
		g.slot(first, m)
		g.coverage(first + 1)
	default:
		return fmt.Errorf("unknown mode %q", *mode)
	}

	if err := g.w.Flush(); err != nil {
		return err
	}

	if err := g.writeCommittees(*committeesOut); err != nil {
		return err
	}

	fmt.Printf("{\"events\": %d, \"slots\": %d, \"first_slot\": %d}\n", g.count, *slots, first)

	return nil
}

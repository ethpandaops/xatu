// Command el-peer runs mock execution-layer devp2p peers for mimicry benchmarks.
package main

import (
	"bufio"
	"crypto/ecdsa"
	"encoding/binary"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"math"
	"math/big"
	"math/rand/v2"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/core"
	"github.com/ethereum/go-ethereum/core/forkid"
	"github.com/ethereum/go-ethereum/core/types"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/crypto/kzg4844"
	"github.com/ethereum/go-ethereum/eth/protocols/eth"
	"github.com/ethereum/go-ethereum/p2p"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"github.com/ethereum/go-ethereum/params"
	"github.com/ethereum/go-ethereum/rlp"
	"github.com/holiman/uint256"
)

const (
	chainID         = 1
	numSenders      = 4096
	numBlobSenders  = 64
	maxAnnounce     = 1024
	poolMagic       = "elpeerpool3"
	headBlockNumber = 24_000_000
)

var clientNames = []string{
	"Geth/v1.17.6-stable-0a1b2c3d/linux-amd64/go1.25.4",
	"Nethermind/v1.35.2+5c2f9e1a/linux-x64/dotnet9.0.10",
	"besu/v25.11.0/linux-x86_64/openjdk-java-21",
	"erigon/3.3.1/linux-amd64/go1.24.9",
	"reth/v1.9.3-1f2e3d4/x86_64-unknown-linux-gnu",
}

type txEntry struct {
	hash common.Hash
	typ  byte
	size uint32
	enc  []byte
}

type status68 struct {
	ProtocolVersion uint32
	NetworkID       uint64
	TD              *big.Int
	Head            common.Hash
	Genesis         common.Hash
	ForkID          forkid.ID
}

type announcement struct {
	types   []byte
	sizes   []uint32
	hashes  []common.Hash
	idx     []int32
	full    []rlp.RawValue
	fullIdx []int32
}

type conn struct {
	out       chan announcement
	peer      *p2p.Peer
	onRequest atomic.Bool
}

type peerStats struct {
	requests  atomic.Int64
	hashes    atomic.Int64
	idleNanos atomic.Int64
	longGaps  atomic.Int64
	longNanos atomic.Int64
	lastResp  atomic.Int64
}

type hub struct {
	peerStats []peerStats
	pool      []txEntry
	index     map[common.Hash]int32
	requested []uint32
	wire      []uint32
	wiredAt   []int64
	reqAt     []int64
	peers     []atomic.Pointer[conn]
	overlap   int
	direct    int
	window    int64

	cursor     atomic.Int64
	limit      atomic.Int64
	announced  atomic.Int64
	reqCount   atomic.Int64
	forgiven   atomic.Int64
	served     atomic.Int64
	annDropped atomic.Int64
	exhausted  atomic.Bool
	rateBits   atomic.Uint64
	maxMode    atomic.Bool
	progress   chan struct{}
	lastChange atomic.Int64
}

func main() {
	var (
		numPeers  = flag.Int("peers", 4, "number of mock peers")
		host      = flag.String("host", "127.0.0.1", "listen host")
		basePort  = flag.Int("port", 30401, "first peer TCP port")
		control   = flag.String("control", "127.0.0.1:18546", "HTTP control address")
		poolSize  = flag.Int("txs", 400_000, "number of pre-generated non-blob transactions")
		blobs     = flag.Int("blobs", 400, "number of pre-generated blob transactions")
		seed      = flag.Uint64("seed", 1, "deterministic seed for keys and transactions")
		cacheDir  = flag.String("cache", "/tmp/bench/mimicry", "directory for the generated pool cache")
		overlap   = flag.Int("overlap", 2, "number of peers announcing each transaction")
		direct    = flag.Int("direct-every", 20, "send every Nth transaction in full via Transactions (0 disables)")
		versions  = flag.String("versions", "70,69,68", "eth protocol versions to offer")
		rateFlag  = flag.String("rate", "0", "initial unique transactions per second, or max")
		window    = flag.Int64("window", 20_000, "max announced but not yet requested transactions in max mode")
		printOnly = flag.Bool("print-enodes", false, "print the peers' enode URLs and exit")
	)

	flag.Parse()

	keys := make([]*ecdsa.PrivateKey, *numPeers)
	for i := range keys {
		keys[i] = deriveKey(*seed, "peer", uint64(i))
	}

	if *printOnly {
		for i, k := range keys {
			fmt.Println(enode.NewV4(&k.PublicKey, parseIP(*host), *basePort+i, 0).URLv4())
		}

		return
	}

	start := time.Now()
	pool := loadOrGenerate(*cacheDir, *poolSize, *blobs, *seed)
	log.Printf("pool ready: %d transactions in %s", len(pool), time.Since(start).Round(time.Millisecond))

	h := &hub{
		pool:      pool,
		index:     make(map[common.Hash]int32, len(pool)),
		requested: make([]uint32, len(pool)),
		wire:      make([]uint32, len(pool)),
		wiredAt:   make([]int64, len(pool)),
		reqAt:     make([]int64, len(pool)),
		peers:     make([]atomic.Pointer[conn], *numPeers),
		peerStats: make([]peerStats, *numPeers),
		overlap:   max(1, min(*overlap, *numPeers)),
		direct:    *direct,
		window:    *window,
		progress:  make(chan struct{}, 1),
	}
	for i, tx := range pool {
		h.index[tx.hash] = int32(i)
	}

	h.setRate(*rateFlag)

	genesis := core.DefaultGenesisBlock().ToBlock()
	fid := forkid.NewID(params.MainnetChainConfig, genesis, headBlockNumber, uint64(time.Now().Unix()))
	head := crypto.Keccak256Hash([]byte("el-peer-head"))

	var offered []uint
	for _, v := range strings.Split(*versions, ",") {
		n, err := strconv.Atoi(strings.TrimSpace(v))
		if err != nil {
			log.Fatalf("invalid version %q", v)
		}

		offered = append(offered, uint(n))
	}

	for i, key := range keys {
		var protocols []p2p.Protocol

		for _, v := range offered {
			version := v
			length := uint64(18)

			if version == 68 {
				length = 17
			}

			peerIdx := i
			protocols = append(protocols, p2p.Protocol{
				Name:    "eth",
				Version: version,
				Length:  length,
				Run: func(p *p2p.Peer, rw p2p.MsgReadWriter) error {
					return h.runPeer(peerIdx, version, p, rw, genesis.Hash(), head, fid)
				},
			})
		}

		srv := &p2p.Server{Config: p2p.Config{
			PrivateKey:  key,
			MaxPeers:    64,
			NoDiscovery: true,
			NoDial:      true,
			Name:        clientNames[i%len(clientNames)],
			ListenAddr:  fmt.Sprintf("%s:%d", *host, *basePort+i),
			Protocols:   protocols,
		}}
		if err := srv.Start(); err != nil {
			log.Fatalf("start peer %d: %v", i, err)
		}

		log.Printf("peer %d listening: %s", i, srv.Self().URLv4())
	}

	go h.schedule()

	mux := http.NewServeMux()
	mux.HandleFunc("POST /rate", func(w http.ResponseWriter, r *http.Request) {
		h.setRate(r.URL.Query().Get("tps"))

		if l := r.URL.Query().Get("limit"); l != "" {
			n, _ := strconv.ParseInt(l, 10, 64)
			h.limit.Store(n)
		}
		_ = json.NewEncoder(w).Encode(h.stats())
	})
	mux.HandleFunc("GET /stats", func(w http.ResponseWriter, _ *http.Request) {
		_ = json.NewEncoder(w).Encode(h.stats())
	})
	mux.HandleFunc("POST /disconnect", func(w http.ResponseWriter, r *http.Request) {
		n := h.disconnect(r.URL.Query().Get("peer"), r.URL.Query().Get("on"))
		_ = json.NewEncoder(w).Encode(map[string]int{"peers": n})
	})
	mux.HandleFunc("GET /fetch-delay", func(w http.ResponseWriter, _ *http.Request) {
		_ = json.NewEncoder(w).Encode(h.fetchDelay())
	})
	mux.HandleFunc("GET /txs", func(w http.ResponseWriter, r *http.Request) {
		h.dumpTxs(w, r.URL.Query().Get("set"), r.URL.Query().Get("times") != "")
	})
	log.Printf("control listening on %s", *control)
	log.Fatal(http.ListenAndServe(*control, mux))
}

func parseIP(host string) []byte {
	ip := make([]byte, 0, 4)

	for _, part := range strings.Split(host, ".") {
		n, _ := strconv.Atoi(part)
		ip = append(ip, byte(n))
	}

	return ip
}

func deriveKey(seed uint64, label string, i uint64) *ecdsa.PrivateKey {
	buf := make([]byte, 16)
	binary.BigEndian.PutUint64(buf, seed)
	binary.BigEndian.PutUint64(buf[8:], i)

	for n := uint64(0); ; n++ {
		k, err := crypto.ToECDSA(crypto.Keccak256([]byte(label), buf, []byte{byte(n)}))
		if err == nil {
			return k
		}
	}
}

func (h *hub) setRate(v string) {
	if v == "max" {
		h.maxMode.Store(true)
		h.rateBits.Store(math.Float64bits(0))

		return
	}

	f, err := strconv.ParseFloat(v, 64)
	if err != nil {
		f = 0
	}

	h.maxMode.Store(false)
	h.rateBits.Store(math.Float64bits(f))
}

func (h *hub) stats() map[string]any {
	ready := 0

	for i := range h.peers {
		if h.peers[i].Load() != nil {
			ready++
		}
	}

	mode := strconv.FormatFloat(math.Float64frombits(h.rateBits.Load()), 'f', -1, 64)
	if h.maxMode.Load() {
		mode = "max"
	}

	return map[string]any{
		"mode":        mode,
		"pool":        len(h.pool),
		"cursor":      h.cursor.Load(),
		"announced":   h.announced.Load(),
		"requested":   h.reqCount.Load(),
		"served":      h.served.Load(),
		"ann_dropped": h.annDropped.Load(),
		"peers_ready": ready,
		"per_peer":    h.perPeer(),
		"exhausted":   h.exhausted.Load(),
		"limit":       h.limit.Load(),
	}
}

func (h *hub) disconnect(peer, on string) int {
	n := 0

	for i := range h.peers {
		if peer != "" && peer != "all" && peer != strconv.Itoa(i) {
			continue
		}

		c := h.peers[i].Load()
		if c == nil {
			continue
		}

		if on == "request" {
			c.onRequest.Store(true)
		} else {
			c.peer.Disconnect(p2p.DiscTooManyPeers)
		}

		n++
	}

	return n
}

func (h *hub) dumpTxs(w io.Writer, set string, times bool) {
	bw := bufio.NewWriterSize(w, 1<<20)
	defer bw.Flush()

	for i := range h.pool {
		var v uint32
		if set == "served" {
			v = atomic.LoadUint32(&h.requested[i])
		} else {
			v = atomic.LoadUint32(&h.wire[i])
		}

		switch {
		case v > 0 && times:
			fmt.Fprintf(bw, "%s\t%d\t%d\n", h.pool[i].hash.Hex(), atomic.LoadInt64(&h.wiredAt[i]), atomic.LoadInt64(&h.reqAt[i]))
		case v > 0:
			fmt.Fprintf(bw, "%s\n", h.pool[i].hash.Hex())
		}
	}
}

func (h *hub) fetchDelay() map[string]float64 {
	var ms []float64

	for i := range h.pool {
		w, r := atomic.LoadInt64(&h.wiredAt[i]), atomic.LoadInt64(&h.reqAt[i])
		if w > 0 && r >= w && h.direct > 0 && i%h.direct != 0 {
			ms = append(ms, float64(r-w)/1e6)
		}
	}

	out := map[string]float64{"n": float64(len(ms))}
	if len(ms) == 0 {
		return out
	}

	sort.Float64s(ms)

	sum := 0.0
	for _, v := range ms {
		sum += v
	}

	out["mean_ms"] = sum / float64(len(ms))
	out["p50_ms"] = ms[len(ms)/2]
	out["p99_ms"] = ms[len(ms)*99/100]

	return out
}

func (h *hub) perPeer() []map[string]int64 {
	out := make([]map[string]int64, len(h.peerStats))
	for i := range h.peerStats {
		ps := &h.peerStats[i]
		out[i] = map[string]int64{
			"requests":   ps.requests.Load(),
			"hashes":     ps.hashes.Load(),
			"idle_ms":    ps.idleNanos.Load() / 1e6,
			"gaps_100ms": ps.longGaps.Load(),
			"gap_ms":     ps.longNanos.Load() / 1e6,
		}
	}

	return out
}

func (h *hub) markRequested(i int32) {
	atomic.CompareAndSwapInt64(&h.reqAt[i], 0, time.Now().UnixNano())

	if atomic.CompareAndSwapUint32(&h.requested[i], 0, 1) {
		h.reqCount.Add(1)
		h.lastChange.Store(time.Now().UnixNano())

		select {
		case h.progress <- struct{}{}:
		default:
		}
	}
}

func (h *hub) schedule() {
	last := time.Now()
	carry := 0.0

	for {
		if h.maxMode.Load() {
			outstanding := h.announced.Load() - h.reqCount.Load() - h.forgiven.Load()
			if outstanding >= h.window {
				select {
				case <-h.progress:
				case <-time.After(5 * time.Millisecond):
				}

				if time.Since(time.Unix(0, h.lastChange.Load())) > 2*time.Second {
					h.forgiven.Add(outstanding)
					h.lastChange.Store(time.Now().UnixNano())
				}

				continue
			}

			if !h.dispatch(int(min(int64(maxAnnounce), h.window-outstanding))) {
				time.Sleep(10 * time.Millisecond)
			}

			last = time.Now()

			continue
		}

		rate := math.Float64frombits(h.rateBits.Load())
		time.Sleep(100 * time.Millisecond)

		now := time.Now()
		carry += rate * now.Sub(last).Seconds()
		last = now

		if rate <= 0 {
			carry = 0

			continue
		}

		n := int(carry)
		carry -= float64(n)

		for n > 0 {
			chunk := min(n, maxAnnounce)
			if !h.dispatch(chunk) {
				break
			}

			n -= chunk
		}
	}
}

func (h *hub) ready() []int {
	var out []int

	for i := range h.peers {
		if h.peers[i].Load() != nil {
			out = append(out, i)
		}
	}

	return out
}

func (h *hub) dispatch(n int) bool {
	ready := h.ready()
	if len(ready) == 0 || n <= 0 {
		return false
	}

	size := int64(len(h.pool))
	if l := h.limit.Load(); l > 0 {
		size = min(size, l)
	}

	start := h.cursor.Add(int64(n)) - int64(n)
	if start >= size {
		h.exhausted.Store(true)
		h.cursor.Store(size)

		return false
	}

	end := min(start+int64(n), size)
	batches := make(map[int]*announcement)
	numPeers := len(h.peers)

	for pos := start; pos < end; pos++ {
		tx := &h.pool[pos]
		sent := 0

		for j := 0; j < h.overlap; j++ {
			peer := int(pos+int64(j)) % numPeers
			if h.peers[peer].Load() == nil {
				continue
			}

			b := batches[peer]
			if b == nil {
				b = &announcement{}
				batches[peer] = b
			}

			if j == 0 && h.direct > 0 && pos%int64(h.direct) == 0 && tx.typ != types.BlobTxType {
				b.full = append(b.full, tx.enc)
				b.fullIdx = append(b.fullIdx, int32(pos))
				h.markRequested(int32(pos))
			} else {
				b.types = append(b.types, tx.typ)
				b.sizes = append(b.sizes, tx.size)
				b.hashes = append(b.hashes, tx.hash)
				b.idx = append(b.idx, int32(pos))
			}

			sent++
		}

		if sent == 0 {
			peer := ready[int(pos)%len(ready)]

			b := batches[peer]
			if b == nil {
				b = &announcement{}
				batches[peer] = b
			}

			b.types = append(b.types, tx.typ)
			b.sizes = append(b.sizes, tx.size)
			b.hashes = append(b.hashes, tx.hash)
			b.idx = append(b.idx, int32(pos))
		}
	}

	h.announced.Add(end - start)

	for peer, b := range batches {
		if c := h.peers[peer].Load(); c != nil {
			select {
			case c.out <- *b:
			default:
				h.annDropped.Add(int64(len(b.hashes) + len(b.full)))
			}
		}
	}

	if end == size {
		h.exhausted.Store(true)
	}

	return true
}

func (h *hub) runPeer(idx int, version uint, p *p2p.Peer, rw p2p.MsgReadWriter, genesis, head common.Hash, fid forkid.ID) error {
	var ours any
	if version == 68 {
		ours = &status68{ProtocolVersion: 68, NetworkID: chainID, TD: big.NewInt(1), Head: head, Genesis: genesis, ForkID: fid}
	} else {
		ours = &eth.StatusPacket{
			ProtocolVersion: uint32(version), NetworkID: chainID, Genesis: genesis, ForkID: fid,
			EarliestBlock: 0, LatestBlock: headBlockNumber, LatestBlockHash: head,
		}
	}

	if err := p2p.Send(rw, eth.StatusMsg, ours); err != nil {
		return err
	}

	msg, err := rw.ReadMsg()
	if err != nil {
		return err
	}

	if msg.Code != eth.StatusMsg {
		return fmt.Errorf("expected status, got %d", msg.Code)
	}

	var theirGenesis common.Hash

	if version == 68 {
		var s status68
		if err := msg.Decode(&s); err != nil {
			return err
		}

		theirGenesis = s.Genesis
	} else {
		var s eth.StatusPacket
		if err := msg.Decode(&s); err != nil {
			return err
		}

		theirGenesis = s.Genesis
	}

	if theirGenesis != genesis {
		return errors.New("genesis mismatch")
	}

	c := &conn{out: make(chan announcement, 4096), peer: p}
	done := make(chan struct{})

	defer close(done)

	go func() {
		for {
			select {
			case <-done:
				return
			case a := <-c.out:
				if len(a.full) > 0 {
					if err := p2p.Send(rw, eth.TransactionsMsg, a.full); err != nil {
						return
					}

					now := time.Now().UnixNano()
					for _, i := range a.fullIdx {
						atomic.AddUint32(&h.wire[i], 1)
						atomic.CompareAndSwapInt64(&h.wiredAt[i], 0, now)
					}
				}

				if len(a.hashes) > 0 {
					pkt := eth.NewPooledTransactionHashesPacket71{Types: a.types, Sizes: a.sizes, Hashes: a.hashes}
					if err := p2p.Send(rw, eth.NewPooledTransactionHashesMsg, &pkt); err != nil {
						return
					}

					now := time.Now().UnixNano()
					for _, i := range a.idx {
						atomic.AddUint32(&h.wire[i], 1)
						atomic.CompareAndSwapInt64(&h.wiredAt[i], 0, now)
					}
				}
			}
		}
	}()

	h.peers[idx].Store(c)
	defer h.peers[idx].CompareAndSwap(c, nil)

	log.Printf("peer %d: mimicry connected (eth/%d)", idx, version)

	for {
		msg, err := rw.ReadMsg()
		if err != nil {
			log.Printf("peer %d: disconnected: %v", idx, err)

			return err
		}

		switch msg.Code {
		case eth.GetPooledTransactionsMsg:
			if c.onRequest.Load() {
				log.Printf("peer %d: dropping connection on GetPooledTransactions", idx)

				return errors.New("disconnect on request")
			}

			ps := &h.peerStats[idx]
			if last := ps.lastResp.Load(); last > 0 {
				gap := time.Now().UnixNano() - last
				ps.idleNanos.Add(gap)

				if gap > int64(100*time.Millisecond) {
					ps.longGaps.Add(1)
					ps.longNanos.Add(gap)
				}
			}
			var req eth.GetPooledTransactionsPacket
			if err := msg.Decode(&req); err != nil {
				return err
			}

			resp := eth.PooledTransactionsRLPPacket{RequestId: req.RequestId}

			for _, hash := range req.GetPooledTransactionsRequest {
				if i, ok := h.index[hash]; ok {
					resp.PooledTransactionsRLPResponse = append(resp.PooledTransactionsRLPResponse, h.pool[i].enc)
					h.markRequested(i)
				}
			}

			h.served.Add(int64(len(resp.PooledTransactionsRLPResponse)))
			ps.requests.Add(1)
			ps.hashes.Add(int64(len(req.GetPooledTransactionsRequest)))

			if err := p2p.Send(rw, eth.PooledTransactionsMsg, &resp); err != nil {
				return err
			}

			ps.lastResp.Store(time.Now().UnixNano())
		default:
			if err := msg.Discard(); err != nil {
				return err
			}
		}
	}
}

func loadOrGenerate(dir string, n, blobs int, seed uint64) []txEntry {
	path := filepath.Join(dir, fmt.Sprintf("pool-%d-%d-%d.bin", seed, n, blobs))
	if pool, err := mapPool(path); err == nil {
		return pool
	}

	if err := os.MkdirAll(dir, 0o755); err != nil {
		log.Fatalf("pool cache dir: %v", err)
	}

	if err := generate(path, n, blobs, seed); err != nil {
		log.Fatalf("generating pool: %v", err)
	}

	pool, err := mapPool(path)
	if err != nil {
		log.Fatalf("mapping pool: %v", err)
	}

	return pool
}

func mapPool(path string) ([]txEntry, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()

	info, err := f.Stat()
	if err != nil {
		return nil, err
	}

	data, err := syscall.Mmap(int(f.Fd()), 0, int(info.Size()), syscall.PROT_READ, syscall.MAP_SHARED)
	if err != nil {
		return nil, err
	}

	if len(data) < len(poolMagic)+4 || string(data[:len(poolMagic)]) != poolMagic {
		return nil, errors.New("bad pool cache")
	}

	count := int(binary.BigEndian.Uint32(data[len(poolMagic):]))
	offsets := data[len(data)-8*count:]
	pool := make([]txEntry, count)

	for i := range pool {
		off := binary.BigEndian.Uint64(offsets[8*i:])
		rec := data[off:]
		tx := &pool[i]
		copy(tx.hash[:], rec[:32])
		tx.typ = rec[32]
		tx.size = binary.BigEndian.Uint32(rec[33:])
		l := binary.BigEndian.Uint32(rec[37:])
		tx.enc = rec[41 : 41+l : 41+l]
	}

	return pool, nil
}

func generate(path string, n, blobs int, seed uint64) error {
	signer := types.LatestSignerForChainID(big.NewInt(chainID))

	senders := make([]*ecdsa.PrivateKey, numSenders)
	for i := range senders {
		senders[i] = deriveKey(seed, "sender", uint64(i))
	}

	blobSenders := make([]*ecdsa.PrivateKey, numBlobSenders)
	for i := range blobSenders {
		blobSenders[i] = deriveKey(seed, "blob-sender", uint64(i))
	}

	every := n + 1
	if blobs > 0 {
		every = max(1, n/blobs)
	}

	type slot struct {
		blob bool
		idx  int
	}

	var order []slot

	for i := range n {
		order = append(order, slot{idx: i})
		if b := i / every; i%every == every-1 && b < blobs {
			order = append(order, slot{blob: true, idx: b})
		}
	}

	tmp := path + ".tmp"

	f, err := os.Create(tmp)
	if err != nil {
		return err
	}

	w := bufio.NewWriterSize(f, 1<<20)
	_, _ = w.WriteString(poolMagic)
	_ = binary.Write(w, binary.BigEndian, uint32(len(order)))

	offset := uint64(len(poolMagic) + 4)
	offsets := make([]uint64, 0, len(order))
	workers := runtime.NumCPU()
	const block = 8192

	for start := 0; start < len(order); start += block {
		chunk := order[start:min(start+block, len(order))]
		out := make([]txEntry, len(chunk))

		var wg sync.WaitGroup

		for wk := range workers {
			wg.Add(1)

			go func() {
				defer wg.Done()

				for j := wk; j < len(chunk); j += workers {
					if chunk[j].blob {
						out[j] = entry(makeBlobTx(signer, blobSenders, seed, uint64(chunk[j].idx)))
					} else {
						out[j] = entry(makeTx(signer, senders, seed, uint64(chunk[j].idx)))
					}
				}
			}()
		}

		wg.Wait()

		for _, tx := range out {
			offsets = append(offsets, offset)
			_, _ = w.Write(tx.hash[:])
			_ = w.WriteByte(tx.typ)
			_ = binary.Write(w, binary.BigEndian, tx.size)
			_ = binary.Write(w, binary.BigEndian, uint32(len(tx.enc)))
			_, _ = w.Write(tx.enc)
			offset += uint64(41 + len(tx.enc))
		}

		if start/block%10 == 0 {
			log.Printf("generated %d/%d transactions", start+len(chunk), len(order))
		}
	}

	for _, off := range offsets {
		_ = binary.Write(w, binary.BigEndian, off)
	}

	if err := w.Flush(); err != nil {
		return err
	}

	if err := f.Close(); err != nil {
		return err
	}

	return os.Rename(tmp, path)
}

func entry(tx *types.Transaction) txEntry {
	enc, err := rlp.EncodeToBytes(tx)
	if err != nil {
		log.Fatalf("encode tx: %v", err)
	}

	return txEntry{hash: tx.Hash(), typ: tx.Type(), size: uint32(tx.Size()), enc: enc}
}

func gwei(r *rand.Rand, lo, hi float64) *big.Int {
	v := lo + r.Float64()*(hi-lo)

	return new(big.Int).SetUint64(uint64(v * 1e9))
}

func address(r *rand.Rand) common.Address {
	var a common.Address
	for i := range a {
		a[i] = byte(r.Uint32())
	}

	return a
}

func calldata(r *rand.Rand, size int) []byte {
	if size == 0 {
		return nil
	}

	data := make([]byte, 4, size)
	binary.BigEndian.PutUint32(data, r.Uint32())

	for len(data) < size {
		word := make([]byte, 32)

		switch r.IntN(4) {
		case 0, 1:
			for i := 12; i < 32; i++ {
				word[i] = byte(r.Uint32())
			}
		case 2:
			binary.BigEndian.PutUint64(word[24:], r.Uint64()>>uint(r.IntN(48)))
		default:
			for i := range word {
				word[i] = byte(r.Uint32())
			}
		}

		data = append(data, word[:min(32, size-len(data))]...)
	}

	return data
}

func makeTx(signer types.Signer, senders []*ecdsa.PrivateKey, seed, i uint64) *types.Transaction {
	r := rand.New(rand.NewPCG(seed, i))
	key := senders[i%numSenders]
	nonce := i / numSenders
	to := address(r)
	value := new(big.Int).Rsh(new(big.Int).SetUint64(r.Uint64()), uint(r.IntN(64)))

	var size int

	switch p := r.IntN(100); {
	case p < 35:
		size = 0
	case p < 89:
		size = 68 + r.IntN(530)
	case p < 99:
		size = 1024 + r.IntN(3072)
	default:
		size = 8192 + r.IntN(4096)
	}

	data := calldata(r, size)
	gas := uint64(21_000 + 16*len(data) + r.IntN(200_000))
	tip := gwei(r, 0.01, 2)
	feeCap := new(big.Int).Add(tip, gwei(r, 0.2, 30))

	var inner types.TxData

	switch p := r.IntN(100); {
	case p < 12:
		inner = &types.LegacyTx{Nonce: nonce, GasPrice: feeCap, Gas: gas, To: &to, Value: value, Data: data}
	case p < 15:
		var al types.AccessList
		for range 1 + r.IntN(3) {
			t := types.AccessTuple{Address: address(r)}
			for range 1 + r.IntN(4) {
				t.StorageKeys = append(t.StorageKeys, common.BigToHash(new(big.Int).SetUint64(r.Uint64())))
			}

			al = append(al, t)
		}

		inner = &types.AccessListTx{
			ChainID: big.NewInt(chainID), Nonce: nonce, GasPrice: feeCap, Gas: gas, To: &to, Value: value, Data: data, AccessList: al,
		}
	case p < 93:
		inner = &types.DynamicFeeTx{
			ChainID: big.NewInt(chainID), Nonce: nonce, GasTipCap: tip, GasFeeCap: feeCap, Gas: gas, To: &to, Value: value, Data: data,
		}
	default:
		var auths []types.SetCodeAuthorization

		for range 1 + r.IntN(2) {
			auth, err := types.SignSetCode(senders[r.IntN(numSenders)], types.SetCodeAuthorization{
				ChainID: *uint256.NewInt(chainID), Address: address(r), Nonce: r.Uint64N(1000),
			})
			if err != nil {
				log.Fatalf("sign auth: %v", err)
			}

			auths = append(auths, auth)
		}

		inner = &types.SetCodeTx{
			ChainID: uint256.NewInt(chainID), Nonce: nonce, GasTipCap: uint256.MustFromBig(tip),
			GasFeeCap: uint256.MustFromBig(feeCap), Gas: gas, To: to, Value: uint256.MustFromBig(value),
			Data: data, AuthList: auths,
		}
	}

	tx, err := types.SignNewTx(key, signer, inner)
	if err != nil {
		log.Fatalf("sign tx: %v", err)
	}

	return tx
}

func makeBlobTx(signer types.Signer, senders []*ecdsa.PrivateKey, seed, i uint64) *types.Transaction {
	r := rand.New(rand.NewPCG(seed^0xb10b, i))
	count := 1 + r.IntN(2)
	cellProofs := i%10 == 0

	var (
		blobList []kzg4844.Blob
		commits  []kzg4844.Commitment
		proofs   []kzg4844.Proof
	)

	for range count {
		var blob kzg4844.Blob

		filled := int(float64(len(blob)/32) * (0.2 + 0.8*r.Float64()))
		for fe := range filled {
			for b := 1; b < 32; b++ {
				blob[fe*32+b] = byte(r.Uint32())
			}
		}

		commit, err := kzg4844.BlobToCommitment(&blob)
		if err != nil {
			log.Fatalf("blob commitment: %v", err)
		}

		if cellProofs {
			ps, err := kzg4844.ComputeCellProofs(&blob)
			if err != nil {
				log.Fatalf("cell proofs: %v", err)
			}

			proofs = append(proofs, ps...)
		} else {
			proof, err := kzg4844.ComputeBlobProof(&blob, commit)
			if err != nil {
				log.Fatalf("blob proof: %v", err)
			}

			proofs = append(proofs, proof)
		}

		blobList = append(blobList, blob)
		commits = append(commits, commit)
	}

	version := types.BlobSidecarVersion0
	if cellProofs {
		version = types.BlobSidecarVersion1
	}

	sidecar := types.NewBlobTxSidecar(version, blobList, commits, proofs)
	tip := gwei(r, 0.5, 3)

	tx, err := types.SignNewTx(senders[i%numBlobSenders], signer, &types.BlobTx{
		ChainID:    uint256.NewInt(chainID),
		Nonce:      i / numBlobSenders,
		GasTipCap:  uint256.MustFromBig(tip),
		GasFeeCap:  uint256.MustFromBig(new(big.Int).Add(tip, gwei(r, 1, 40))),
		Gas:        21_000,
		To:         address(r),
		Value:      uint256.NewInt(0),
		BlobFeeCap: uint256.MustFromBig(gwei(r, 1, 20)),
		BlobHashes: sidecar.BlobHashes(),
		Sidecar:    sidecar,
	})
	if err != nil {
		log.Fatalf("sign blob tx: %v", err)
	}

	return tx
}

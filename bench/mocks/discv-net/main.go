package main

import (
	"crypto/ecdsa"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"fmt"
	"math/rand"
	"net"
	"net/http"
	_ "net/http/pprof"
	"os"
	"os/signal"
	"runtime/debug"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	gcrypto "github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/log"
	"github.com/ethereum/go-ethereum/p2p/discover"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"github.com/ethereum/go-ethereum/p2p/enr"
	"github.com/ethereum/go-ethereum/rlp"
)

type options struct {
	nodes       int
	elFrac      float64
	rlpx        int
	libp2p      int
	peers       int
	ipPrefix    string
	port        int
	bootOut     string
	bootCount   int
	beaconAddr  string
	controlAddr string
	seed        int64
	startBatch  int
	dbGroup     int
	printBoot   bool
	printFake   int
	memLimitMB  int
}

type ethEntry struct {
	ForkID forkID
	Rest   []rlp.RawValue `rlp:"tail"`
}

func (ethEntry) ENRKey() string { return "eth" }

type forkID struct {
	Hash [4]byte
	Next uint64
}

type eth2Entry []byte

func (eth2Entry) ENRKey() string { return "eth2" }

type attnetsEntry []byte

func (attnetsEntry) ENRKey() string { return "attnets" }

type syncnetsEntry []byte

func (syncnetsEntry) ENRKey() string { return "syncnets" }

type node struct {
	mu      sync.Mutex
	idx     int
	gen     int
	ip      net.IP
	el      bool
	rlpx    bool
	libp2p  bool
	key     *ecdsa.PrivateKey
	busy    atomic.Bool
	db      *nodeDB
	ln      *enode.LocalNode
	conn    *net.UDPConn
	v4      *discover.UDPv4
	v5      *discover.UDPv5
	closers []func()
}

type nodeDB struct {
	db       *enode.DB
	assigned int
	refs     int
}

type createdID struct {
	id string
	at int64
}

type mocknet struct {
	opts      options
	nodes     []*node
	rng       *rand.Rand
	rngMu     sync.Mutex
	cursor    int
	churned   atomic.Int64
	churn     atomic.Int64
	oldest    atomic.Bool
	bridged   atomic.Bool
	rotations chan *node
	createdMu sync.Mutex
	created   []createdID
	chain     *chain
	dbMu      sync.Mutex
	dbs       []*nodeDB
	rotDB     *nodeDB
}

func main() {
	var o options

	flag.IntVar(&o.nodes, "n", 200, "number of nodes")
	flag.Float64Var(&o.elFrac, "el-frac", 0.5, "fraction of nodes that advertise an execution layer (eth) ENR entry; the rest advertise eth2")
	flag.IntVar(&o.rlpx, "rlpx", 20, "number of execution nodes that accept RLPx and answer eth Status")
	flag.IntVar(&o.libp2p, "libp2p", 20, "number of consensus nodes that accept libp2p and answer eth2 Status")
	flag.IntVar(&o.peers, "peers", 16, "number of random peers each node is bootstrapped with")
	flag.StringVar(&o.ipPrefix, "ip-prefix", "127.77", "first two octets of the loopback addresses the nodes bind to")
	flag.IntVar(&o.port, "port", 30303, "UDP/TCP port every node uses on its own address")
	flag.StringVar(&o.bootOut, "boot-out", "", "file to write boot node records to (one per line, enr then enode)")
	flag.IntVar(&o.bootCount, "boot-count", 4, "number of boot nodes written to -boot-out")
	flag.StringVar(&o.beaconAddr, "beacon", "127.0.0.1:27152", "listen address of the mock beacon API (empty disables)")
	flag.StringVar(&o.controlAddr, "control", "127.0.0.1:27153", "listen address of the control API")
	flag.Int64Var(&o.seed, "seed", 1, "random seed for topology")
	flag.IntVar(&o.startBatch, "start-batch", 100, "nodes started per batch")
	flag.IntVar(&o.dbGroup, "db-group", 50, "number of nodes sharing one in-memory node database (each costs 4 MB)")
	flag.BoolVar(&o.printBoot, "print-boot", false, "print the deterministic boot node records for the given -n/-seed/-el-frac and exit")
	flag.IntVar(&o.printFake, "print-fake", 0, "print this many signed records of nodes that do not exist (on -ip-prefix, half eth and half eth2) as TSV: enr, ip, eth2 hex, then exit")
	flag.IntVar(&o.memLimitMB, "mem-limit", 0, "soft Go heap limit in MB (0 disables)")
	flag.Parse()

	if o.memLimitMB > 0 {
		debug.SetMemoryLimit(int64(o.memLimitMB) << 20)
	}

	log.SetDefault(log.NewLogger(log.DiscardHandler()))

	n := &mocknet{opts: o, rng: rand.New(rand.NewSource(o.seed)), chain: newChain()}

	if o.printFake > 0 {
		n.printFakeRecords(o.printFake)

		return
	}

	if o.printBoot {
		fmt.Println(strings.Join(n.bootRecords(), "\n"))

		return
	}

	if o.beaconAddr != "" {
		go n.chain.serveBeacon(o.beaconAddr)
	}

	go n.serveControl()

	if err := n.start(); err != nil {
		fmt.Fprintln(os.Stderr, "start:", err)
		os.Exit(1)
	}

	if o.bootOut != "" {
		if err := n.writeBoot(); err != nil {
			fmt.Fprintln(os.Stderr, "boot-out:", err)
			os.Exit(1)
		}
	}

	n.rotations = make(chan *node, 4096)
	for range 32 {
		go n.rotateWorker()
	}

	go n.churnLoop()

	fmt.Fprintf(os.Stderr, "discv-net: %d nodes up (rlpx=%d libp2p=%d)\n", len(n.nodes), o.rlpx, o.libp2p)

	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)
	<-sig
}

func (n *mocknet) ipFor(i int) net.IP {
	return net.ParseIP(fmt.Sprintf("%s.%d.%d", n.opts.ipPrefix, i/250, i%250+1))
}

func (n *mocknet) start() error {
	elCount := int(float64(n.opts.nodes) * n.opts.elFrac)
	for i := 0; i < n.opts.nodes; i++ {
		nd := &node{idx: i, ip: n.ipFor(i), el: i < elCount}
		if nd.el {
			nd.rlpx = i < n.opts.rlpx
		} else {
			nd.libp2p = i-elCount < n.opts.libp2p
		}

		if err := n.prepare(nd); err != nil {
			return err
		}

		n.nodes = append(n.nodes, nd)
	}

	for i, nd := range n.nodes {
		if err := n.listen(nd); err != nil {
			return fmt.Errorf("node %d: %w", nd.idx, err)
		}

		if (i+1)%n.opts.startBatch == 0 {
			fmt.Fprintf(os.Stderr, "discv-net: %d nodes listening\n", i+1)
			time.Sleep(200 * time.Millisecond)
		}
	}

	return nil
}

func (n *mocknet) prepare(nd *node) error {
	key, err := n.keyFor(nd)
	if err != nil {
		return err
	}

	db, err := n.assignDB(nd)
	if err != nil {
		return err
	}

	ln := enode.NewLocalNode(db, key)
	ln.Set(enr.IP(nd.ip))
	ln.Set(enr.UDP(n.opts.port))
	ln.Set(enr.TCP(n.opts.port))
	ln.SetStaticIP(nd.ip)
	ln.SetFallbackUDP(n.opts.port)

	if nd.el {
		ln.Set(ethEntry{ForkID: n.chain.elForkID})
	} else {
		ln.Set(eth2Entry(n.chain.enrForkID()))
		ln.Set(attnetsEntry([]byte{0xff, 0, 0, 0, 0, 0, 0, 0}))
		ln.Set(syncnetsEntry([]byte{0x0f}))
	}

	nd.mu.Lock()
	nd.key, nd.ln = key, ln
	nd.mu.Unlock()

	return nil
}

func (n *mocknet) assignDB(nd *node) (*enode.DB, error) {
	n.dbMu.Lock()
	defer n.dbMu.Unlock()

	var ndb *nodeDB

	if nd.gen == 0 {
		group := nd.idx / n.opts.dbGroup
		for len(n.dbs) <= group {
			db, err := enode.OpenDB("")
			if err != nil {
				return nil, err
			}

			n.dbs = append(n.dbs, &nodeDB{db: db})
		}

		ndb = n.dbs[group]
	} else {
		if n.rotDB == nil || n.rotDB.assigned >= n.opts.dbGroup {
			db, err := enode.OpenDB("")
			if err != nil {
				return nil, err
			}

			n.rotDB = &nodeDB{db: db}
		}

		ndb = n.rotDB
	}

	ndb.assigned++
	ndb.refs++

	if old := nd.db; old != nil {
		old.refs--
		if old.refs == 0 {
			old.db.Close()
		}
	}

	nd.db = ndb

	return ndb.db, nil
}

func (n *mocknet) randomPeers(self int) []*enode.Node {
	n.rngMu.Lock()
	picks := make([]int, 0, n.opts.peers)
	seen := map[int]bool{self: true}

	for len(picks) < n.opts.peers && len(seen) < len(n.nodes) {
		j := n.rng.Intn(len(n.nodes))
		if seen[j] {
			continue
		}

		seen[j] = true
		picks = append(picks, j)
	}
	n.rngMu.Unlock()

	out := make([]*enode.Node, 0, len(picks))

	for _, j := range picks {
		other := n.nodes[j]
		other.mu.Lock()
		if other.ln != nil {
			out = append(out, other.ln.Node())
		}
		other.mu.Unlock()
	}

	return out
}

func (n *mocknet) listen(nd *node) error {
	conn, err := net.ListenUDP("udp4", &net.UDPAddr{IP: nd.ip, Port: n.opts.port})
	if err != nil {
		return err
	}

	boot := n.randomPeers(nd.idx)

	nd.mu.Lock()
	defer nd.mu.Unlock()

	var (
		v4 *discover.UDPv4
		v5 *discover.UDPv5
	)

	if nd.el {
		unhandled := make(chan discover.ReadPacket, 100)

		v4, err = discover.ListenV4(conn, nd.ln, discover.Config{
			PrivateKey:              nd.key,
			Bootnodes:               boot,
			Unhandled:               unhandled,
			PingInterval:            30 * time.Second,
			NoFindnodeLivenessCheck: true,
		})
		if err != nil {
			conn.Close()

			return err
		}

		v5, err = discover.ListenV5(&discover.SharedUDPConn{UDPConn: conn, Unhandled: unhandled}, nd.ln, discover.Config{
			PrivateKey:              nd.key,
			Bootnodes:               boot,
			PingInterval:            30 * time.Second,
			NoFindnodeLivenessCheck: true,
		})
	} else {
		v5, err = discover.ListenV5(conn, nd.ln, discover.Config{
			PrivateKey:              nd.key,
			Bootnodes:               boot,
			PingInterval:            30 * time.Second,
			NoFindnodeLivenessCheck: true,
		})
	}

	if err != nil {
		if v4 != nil {
			v4.Close()
		}

		conn.Close()

		return err
	}

	nd.conn, nd.v4, nd.v5 = conn, v4, v5
	nd.closers = nil

	if nd.rlpx {
		closer, err := startRLPx(nd.key, nd.ip, n.opts.port, nd.idx, n.chain)
		if err != nil {
			return err
		}

		nd.closers = append(nd.closers, closer)
	}

	if nd.libp2p {
		closer, err := startLibp2p(nd.key, nd.ip, n.opts.port, nd.idx, n.chain)
		if err != nil {
			return err
		}

		nd.closers = append(nd.closers, closer)
	}

	return nil
}

func (nd *node) stop() {
	nd.mu.Lock()
	closers, v4, v5 := nd.closers, nd.v4, nd.v5
	nd.closers, nd.v4, nd.v5, nd.conn = nil, nil, nil, nil
	nd.mu.Unlock()

	for _, c := range closers {
		c()
	}

	if v4 != nil {
		v4.Close()
	}

	if v5 != nil {
		v5.Close()
	}
}

func (n *mocknet) rotate(nd *node) error {
	nd.stop()
	nd.gen++

	if err := n.prepare(nd); err != nil {
		return err
	}

	var err error

	for range 20 {
		if err = n.listen(nd); err == nil {
			n.churned.Add(1)
			n.createdMu.Lock()
			n.created = append(n.created, createdID{id: nd.ln.ID().String(), at: time.Now().UnixMilli()})
			n.createdMu.Unlock()

			return nil
		}

		time.Sleep(50 * time.Millisecond)
	}

	return err
}

func (n *mocknet) churnLoop() {
	ticker := time.NewTicker(100 * time.Millisecond)
	defer ticker.Stop()

	var carry float64

	for range ticker.C {
		rate := n.churn.Load()
		if rate <= 0 {
			carry = 0

			continue
		}

		carry += float64(rate) / 10
		for carry >= 1 {
			carry--

			n.rngMu.Lock()
			j := n.rng.Intn(len(n.nodes))
			if n.oldest.Load() {
				j = n.cursor
				n.cursor = (n.cursor + 1) % len(n.nodes)
			}
			n.rngMu.Unlock()

			nd := n.nodes[j]
			if !nd.busy.CompareAndSwap(false, true) {
				continue
			}

			n.rotations <- nd
		}
	}
}

func (n *mocknet) rotateWorker() {
	for nd := range n.rotations {
		if err := n.rotate(nd); err != nil {
			fmt.Fprintln(os.Stderr, "rotate:", err)
		}

		nd.busy.Store(false)
	}
}

func (n *mocknet) keyFor(nd *node) (*ecdsa.PrivateKey, error) {
	if nd.gen > 0 {
		return gcrypto.GenerateKey()
	}

	seed := sha256.Sum256([]byte(fmt.Sprintf("discv-net/%d/%d", n.opts.seed, nd.idx)))

	return gcrypto.ToECDSA(seed[:])
}

func (n *mocknet) bootIndexes() []int {
	out := []int{}
	for i := 0; i < n.opts.bootCount && i < n.opts.nodes; i++ {
		out = append(out, i*n.opts.nodes/n.opts.bootCount)
	}

	return out
}

func (n *mocknet) bootRecords() []string {
	elCount := int(float64(n.opts.nodes) * n.opts.elFrac)
	out := []string{}

	for _, idx := range n.bootIndexes() {
		nd := &node{idx: idx, ip: n.ipFor(idx), el: idx < elCount}

		key, err := n.keyFor(nd)
		if err != nil {
			continue
		}

		var r enr.Record
		r.SetSeq(1)
		r.Set(enr.IPv4(nd.ip))
		r.Set(enr.UDP(n.opts.port))
		r.Set(enr.TCP(n.opts.port))

		if nd.el {
			r.Set(ethEntry{ForkID: n.chain.elForkID})
		} else {
			r.Set(eth2Entry(n.chain.enrForkID()))
			r.Set(attnetsEntry([]byte{0xff, 0, 0, 0, 0, 0, 0, 0}))
			r.Set(syncnetsEntry([]byte{0x0f}))
		}

		if err := enode.SignV4(&r, key); err != nil {
			continue
		}

		node, err := enode.New(enode.ValidSchemes, &r)
		if err != nil {
			continue
		}

		out = append(out, node.String())
	}

	return out
}

func (n *mocknet) printFakeRecords(count int) {
	for i := 0; i < count; i++ {
		seed := sha256.Sum256([]byte(fmt.Sprintf("discv-net/fake/%d/%d", n.opts.seed, i)))

		key, err := gcrypto.ToECDSA(seed[:])
		if err != nil {
			continue
		}

		ip := n.ipFor(i)

		var r enr.Record
		r.SetSeq(1)
		r.Set(enr.IPv4(ip))
		r.Set(enr.UDP(n.opts.port))
		r.Set(enr.TCP(n.opts.port))

		eth2 := ""
		if i%2 == 0 {
			r.Set(ethEntry{ForkID: n.chain.elForkID})
		} else {
			e := n.chain.enrForkID()
			r.Set(eth2Entry(e))
			r.Set(attnetsEntry([]byte{0xff, 0, 0, 0, 0, 0, 0, 0}))
			r.Set(syncnetsEntry([]byte{0x0f}))
			eth2 = fmt.Sprintf("%x", e)
		}

		if err := enode.SignV4(&r, key); err != nil {
			continue
		}

		node, err := enode.New(enode.ValidSchemes, &r)
		if err != nil {
			continue
		}

		fmt.Printf("%s\t%s\t%s\n", node.String(), ip, eth2)
	}
}

func (n *mocknet) writeBoot() error {
	return os.WriteFile(n.opts.bootOut, []byte(strings.Join(n.bootRecords(), "\n")+"\n"), 0o644)
}

func fetchNodes(addr string) ([]*enode.Node, error) {
	rsp, err := http.Get("http://" + addr + "/nodes")
	if err != nil {
		return nil, err
	}
	defer rsp.Body.Close()

	var records []string
	if err := json.NewDecoder(rsp.Body).Decode(&records); err != nil {
		return nil, err
	}

	out := make([]*enode.Node, 0, len(records))
	for _, r := range records {
		node, err := enode.Parse(enode.ValidSchemes, r)
		if err == nil {
			out = append(out, node)
		}
	}

	if len(out) == 0 {
		return nil, fmt.Errorf("no peer nodes at %s", addr)
	}

	return out, nil
}

func (n *mocknet) bridge(peers []*enode.Node, k int) {
	sem := make(chan struct{}, 64)

	var wg sync.WaitGroup

	for _, nd := range n.nodes {
		n.rngMu.Lock()
		targets := make([]*enode.Node, 0, k)
		for range k {
			targets = append(targets, peers[n.rng.Intn(len(peers))])
		}
		n.rngMu.Unlock()

		nd.mu.Lock()
		v4, v5 := nd.v4, nd.v5
		nd.mu.Unlock()

		if v5 == nil {
			continue
		}

		wg.Add(1)
		sem <- struct{}{}

		go func() {
			defer wg.Done()
			defer func() { <-sem }()

			for _, t := range targets {
				if v4 != nil {
					_, _ = v4.Ping(t)
				}

				_, _ = v5.Ping(t)
			}
		}()
	}

	wg.Wait()
	n.bridged.Store(true)
	fmt.Fprintln(os.Stderr, "discv-net: bridge complete")
}

func (n *mocknet) serveControl() {
	mux := http.DefaultServeMux
	mux.HandleFunc("/churn", func(w http.ResponseWriter, r *http.Request) {
		rate, err := strconv.ParseInt(r.URL.Query().Get("rate"), 10, 64)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		n.oldest.Store(r.URL.Query().Get("order") == "oldest")
		n.churn.Store(rate)
		fmt.Fprintf(w, "churn=%d\n", rate)
	})
	mux.HandleFunc("/created", func(w http.ResponseWriter, r *http.Request) {
		since, _ := strconv.ParseInt(r.URL.Query().Get("since"), 10, 64)
		until, err := strconv.ParseInt(r.URL.Query().Get("until"), 10, 64)
		if err != nil {
			until = time.Now().UnixMilli()
		}

		n.createdMu.Lock()
		out := make([]createdID, 0)
		for _, c := range n.created {
			if c.at >= since && c.at < until {
				out = append(out, c)
			}
		}
		n.createdMu.Unlock()

		for _, c := range out {
			fmt.Fprintf(w, "%s\t%d\n", c.id, c.at)
		}
	})
	mux.HandleFunc("/nodes", func(w http.ResponseWriter, _ *http.Request) {
		out := make([]string, 0, len(n.nodes))
		for _, nd := range n.nodes {
			nd.mu.Lock()
			if nd.ln != nil {
				out = append(out, nd.ln.Node().String())
			}
			nd.mu.Unlock()
		}
		_ = json.NewEncoder(w).Encode(out)
	})
	mux.HandleFunc("/bridge", func(w http.ResponseWriter, r *http.Request) {
		k, err := strconv.Atoi(r.URL.Query().Get("k"))
		if err != nil || k <= 0 {
			k = 3
		}

		peers, err := fetchNodes(r.URL.Query().Get("peer"))
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadGateway)

			return
		}

		go n.bridge(peers, k)
		fmt.Fprintf(w, "bridging %d nodes to %d peers\n", len(n.nodes), len(peers))
	})
	mux.HandleFunc("/stats", func(w http.ResponseWriter, _ *http.Request) {
		_ = json.NewEncoder(w).Encode(map[string]any{
			"nodes":    len(n.nodes),
			"churn":    n.churn.Load(),
			"churned":  n.churned.Load(),
			"bridged":  n.bridged.Load(),
			"rlpx":     rlpxStatuses.Load(),
			"libp2p":   libp2pStatuses.Load(),
			"bootnode": n.bootRecords(),
		})
	})

	if err := http.ListenAndServe(n.opts.controlAddr, mux); err != nil {
		fmt.Fprintln(os.Stderr, "control:", err)
		os.Exit(1)
	}
}

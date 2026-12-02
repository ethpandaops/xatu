// Command el-rpc is a mock execution client JSON-RPC endpoint (HTTP and websocket on one port) for the sentry's
// execution watchers.
//
// POST /control with any of {"new","replace","drop","include","consume","queued","failRpc"} changes the per-step
// rates (queued is the share of new transactions that leave a nonce gap) or makes every JSON-RPC call fail with
// HTTP 503; GET /control returns the rates and pool statistics.
package main

import (
	"context"
	"crypto/ecdsa"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"math/big"
	"math/rand/v2"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/common/hexutil"
	"github.com/ethereum/go-ethereum/core/types"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/rpc"
	"github.com/ethereum/go-ethereum/trie"
	"github.com/holiman/uint256"
)

const maxPool = 4000

type rates struct {
	New     int     `json:"new"`
	Replace int     `json:"replace"`
	Drop    int     `json:"drop"`
	Include int     `json:"include"`
	Consume int     `json:"consume"`
	Queued  float64 `json:"queued"`
	FailRPC bool    `json:"failRpc"`
}

type poolTx struct {
	tx   *types.Transaction
	from common.Address
}

type block struct {
	header *types.Header
	hash   common.Hash
	txs    []*types.Transaction
	froms  []common.Address
}

type chain struct {
	mu        sync.Mutex
	rng       *rand.Rand
	chainID   *big.Int
	keys      []*ecdsa.PrivateKey
	addrs     []common.Address
	nonces    map[common.Address]uint64
	pool      map[common.Address]map[uint64]*poolTx
	byHash    map[common.Hash]*poolTx
	blocks    []*block
	blockByNr map[uint64]*block
	blockByH  map[common.Hash]*block
	mined     map[common.Hash]minedTx
	rates     rates
	stats     map[string]int
	subs      *subscribers
	seq       uint64
}

type minedTx struct {
	tx    *types.Transaction
	from  common.Address
	block *block
	index int
}

type subscribers struct {
	mu    sync.Mutex
	heads map[rpc.ID]*rpc.Notifier
	txs   map[rpc.ID]*rpc.Notifier
}

func newChain(seed uint64, chainID int64, senders int, startBlock uint64) *chain {
	c := &chain{
		rng:       rand.New(rand.NewPCG(seed, seed^0x5eed)),
		chainID:   big.NewInt(chainID),
		nonces:    map[common.Address]uint64{},
		pool:      map[common.Address]map[uint64]*poolTx{},
		byHash:    map[common.Hash]*poolTx{},
		blockByNr: map[uint64]*block{},
		blockByH:  map[common.Hash]*block{},
		mined:     map[common.Hash]minedTx{},
		rates:     rates{New: 12, Replace: 2, Drop: 1, Include: 6, Consume: 1, Queued: 0.15},
		stats:     map[string]int{},
		subs:      &subscribers{heads: map[rpc.ID]*rpc.Notifier{}, txs: map[rpc.ID]*rpc.Notifier{}},
	}

	for i := range senders {
		key, err := crypto.ToECDSA(crypto.Keccak256(fmt.Appendf(nil, "xatu-el-rpc-sender-%d", i)))
		if err != nil {
			log.Fatal(err)
		}

		addr := crypto.PubkeyToAddress(key.PublicKey)
		c.keys = append(c.keys, key)
		c.addrs = append(c.addrs, addr)
		c.nonces[addr] = uint64(c.rng.IntN(1000))
	}

	for n := startBlock - 16; n <= startBlock; n++ {
		c.mine(n, time.Now(), nil, nil)
	}

	for range 60 {
		c.addNew()
	}

	return c
}

func (c *chain) latest() *block {
	return c.blocks[len(c.blocks)-1]
}

func (c *chain) mine(number uint64, at time.Time, txs []*types.Transaction, froms []common.Address) []common.Hash {
	parent := common.Hash{}
	if len(c.blocks) > 0 {
		parent = c.latest().hash
	}

	zero := uint64(0)
	excess := uint64(0)
	withdrawals := types.EmptyWithdrawalsHash
	beaconRoot := crypto.Keccak256Hash(fmt.Appendf(nil, "beacon-root-%d", number))
	requests := types.EmptyRequestsHash
	header := &types.Header{
		ParentHash:       parent,
		UncleHash:        types.EmptyUncleHash,
		Coinbase:         common.HexToAddress("0x4838b106fce9647bdf1e7877bf73ce8b0bad5f97"),
		Root:             crypto.Keccak256Hash(fmt.Appendf(nil, "state-root-%d", number)),
		TxHash:           types.DeriveSha(types.Transactions(txs), trie.NewStackTrie(nil)),
		ReceiptHash:      types.EmptyReceiptsHash,
		Difficulty:       new(big.Int),
		Number:           new(big.Int).SetUint64(number),
		GasLimit:         36_000_000,
		GasUsed:          uint64(len(txs)) * 21_000,
		Time:             uint64(at.Unix()),
		Extra:            []byte("xatu-el-rpc"),
		BaseFee:          big.NewInt(1_000_000_000),
		WithdrawalsHash:  &withdrawals,
		BlobGasUsed:      &zero,
		ExcessBlobGas:    &excess,
		ParentBeaconRoot: &beaconRoot,
		RequestsHash:     &requests,
	}

	b := &block{header: header, hash: header.Hash(), txs: txs, froms: froms}
	c.blocks = append(c.blocks, b)
	c.blockByNr[number] = b
	c.blockByH[b.hash] = b

	if len(c.blocks) > 256 {
		old := c.blocks[0]
		c.blocks = c.blocks[1:]
		delete(c.blockByNr, old.header.Number.Uint64())
		delete(c.blockByH, old.hash)
	}

	hashes := make([]common.Hash, len(txs))
	for i, tx := range txs {
		hashes[i] = tx.Hash()
		c.mined[tx.Hash()] = minedTx{tx: tx, from: froms[i], block: b, index: i}
	}

	return hashes
}

func (c *chain) pendingRun(addr common.Address) []uint64 {
	var run []uint64

	for n := c.nonces[addr]; ; n++ {
		if _, ok := c.pool[addr][n]; !ok {
			return run
		}

		run = append(run, n)
	}
}

func (c *chain) poolSize() int {
	return len(c.byHash)
}

func (c *chain) sign(i int, data types.TxData) *types.Transaction {
	tx, err := types.SignNewTx(c.keys[i], types.LatestSignerForChainID(c.chainID), data)
	if err != nil {
		log.Fatal(err)
	}

	return tx
}

func (c *chain) randomBytes(n int) []byte {
	b := make([]byte, n)
	for i := range b {
		b[i] = byte(c.rng.IntN(256))
	}

	return b
}

func (c *chain) accessList() types.AccessList {
	if c.rng.IntN(3) != 0 {
		return nil
	}

	list := types.AccessList{{Address: common.BytesToAddress(c.randomBytes(20)), StorageKeys: []common.Hash{}}}
	for range c.rng.IntN(3) {
		list[0].StorageKeys = append(list[0].StorageKeys, common.BytesToHash(c.randomBytes(32)))
	}

	return list
}

func (c *chain) buildTx(i int, nonce uint64, kind int, minFee int64) *types.Transaction {
	c.seq++

	to := common.BytesToAddress(c.randomBytes(20))
	data := c.randomBytes(c.rng.IntN(160))
	value := big.NewInt(int64(c.rng.IntN(1_000_000)) * 1_000_000_000)
	tip := big.NewInt(minFee/10 + int64(c.rng.IntN(2_000_000_000)) + 1)
	fee := new(big.Int).Add(big.NewInt(minFee+20_000_000_000), tip)
	gas := uint64(21_000 + 16*len(data) + c.rng.IntN(100_000))

	switch kind {
	case 0:
		var toPtr *common.Address
		if c.rng.IntN(8) != 0 {
			toPtr = &to
		}

		inner := &types.LegacyTx{Nonce: nonce, GasPrice: fee, Gas: gas, To: toPtr, Value: value, Data: data}
		if c.rng.IntN(4) == 0 {
			tx, err := types.SignTx(types.NewTx(inner), types.HomesteadSigner{}, c.keys[i])
			if err != nil {
				log.Fatal(err)
			}

			return tx
		}

		return c.sign(i, inner)
	case 1:
		return c.sign(i, &types.AccessListTx{
			ChainID: c.chainID, Nonce: nonce, GasPrice: fee, Gas: gas, To: &to, Value: value, Data: data,
			AccessList: c.accessList(),
		})
	case 2:
		var toPtr *common.Address
		if c.rng.IntN(8) != 0 {
			toPtr = &to
		}

		return c.sign(i, &types.DynamicFeeTx{
			ChainID: c.chainID, Nonce: nonce, GasTipCap: tip, GasFeeCap: fee, Gas: gas, To: toPtr, Value: value,
			Data: data, AccessList: c.accessList(),
		})
	case 3:
		hashes := make([]common.Hash, 1+c.rng.IntN(6))
		for j := range hashes {
			copy(hashes[j][:], c.randomBytes(32))
			hashes[j][0] = 0x01
		}

		return c.sign(i, &types.BlobTx{
			ChainID: uint256.MustFromBig(c.chainID), Nonce: nonce, GasTipCap: uint256.MustFromBig(tip),
			GasFeeCap: uint256.MustFromBig(fee), Gas: gas, To: to, Value: uint256.MustFromBig(value), Data: data,
			AccessList: c.accessList(), BlobFeeCap: uint256.NewInt(uint64(1_000_000 + c.rng.IntN(1_000_000_000))),
			BlobHashes: hashes,
		})
	default:
		auths := make([]types.SetCodeAuthorization, 1+c.rng.IntN(2))
		for j := range auths {
			signer := c.rng.IntN(len(c.keys))

			auth, err := types.SignSetCode(c.keys[signer], types.SetCodeAuthorization{
				ChainID: *uint256.MustFromBig(c.chainID),
				Address: common.BytesToAddress(c.randomBytes(20)),
				Nonce:   uint64(c.rng.IntN(1000)),
			})
			if err != nil {
				log.Fatal(err)
			}

			auths[j] = auth
		}

		return c.sign(i, &types.SetCodeTx{
			ChainID: uint256.MustFromBig(c.chainID), Nonce: nonce, GasTipCap: uint256.MustFromBig(tip),
			GasFeeCap: uint256.MustFromBig(fee), Gas: gas, To: to, Value: uint256.MustFromBig(value), Data: data,
			AccessList: c.accessList(), AuthList: auths,
		})
	}
}

func (c *chain) randomKind() int {
	switch r := c.rng.IntN(100); {
	case r < 20:
		return 0
	case r < 30:
		return 1
	case r < 75:
		return 2
	case r < 90:
		return 3
	default:
		return 4
	}
}

func (c *chain) insert(i int, tx *types.Transaction) {
	addr := c.addrs[i]
	if c.pool[addr] == nil {
		c.pool[addr] = map[uint64]*poolTx{}
	}

	p := &poolTx{tx: tx, from: addr}
	c.pool[addr][tx.Nonce()] = p
	c.byHash[tx.Hash()] = p
}

func (c *chain) remove(p *poolTx) {
	delete(c.pool[p.from], p.tx.Nonce())
	delete(c.byHash, p.tx.Hash())

	if len(c.pool[p.from]) == 0 {
		delete(c.pool, p.from)
	}
}

func (c *chain) senderIndex(addr common.Address) int {
	for i, a := range c.addrs {
		if a == addr {
			return i
		}
	}

	return 0
}

func (c *chain) addNew() common.Hash {
	i := c.rng.IntN(len(c.keys))
	addr := c.addrs[i]

	next := c.nonces[addr]
	for n := range c.pool[addr] {
		if n+1 > next {
			next = n + 1
		}
	}

	if c.rng.Float64() < c.rates.Queued {
		next += 1 + uint64(c.rng.IntN(2))
	}

	tx := c.buildTx(i, next, c.randomKind(), 0)
	c.insert(i, tx)
	c.stats["new"]++

	return tx.Hash()
}

func (c *chain) sortedPool() []*poolTx {
	all := make([]*poolTx, 0, len(c.byHash))
	for _, p := range c.byHash {
		all = append(all, p)
	}

	sort.Slice(all, func(a, b int) bool {
		return strings.Compare(all[a].tx.Hash().Hex(), all[b].tx.Hash().Hex()) < 0
	})

	return all
}

func (c *chain) pendingHeads() []*poolTx {
	var heads []*poolTx

	for _, addr := range c.addrs {
		if p, ok := c.pool[addr][c.nonces[addr]]; ok {
			heads = append(heads, p)
		}
	}

	return heads
}

func (c *chain) step(at time.Time) {
	c.mu.Lock()

	var (
		included   []*types.Transaction
		froms      []common.Address
		newHashes  []common.Hash
		heads      = c.pendingHeads()
		consumeIdx = c.rng.Perm(len(heads))
	)

	includeN := min(c.rates.Include, len(heads))
	for k := 0; k < includeN; k++ {
		p := heads[consumeIdx[k]]
		c.remove(p)
		c.nonces[p.from]++
		included = append(included, p.tx)
		froms = append(froms, p.from)
		c.stats["include"]++
	}

	consumeN := min(c.rates.Consume, len(heads)-includeN)
	for k := 0; k < consumeN; k++ {
		p := heads[consumeIdx[includeN+k]]
		c.remove(p)

		other := c.buildTx(c.senderIndex(p.from), p.tx.Nonce(), 2, 0)
		c.nonces[p.from]++
		included = append(included, other)
		froms = append(froms, p.from)
		c.stats["consume"]++
	}

	pooled := c.sortedPool()
	c.rng.Shuffle(len(pooled), func(a, b int) { pooled[a], pooled[b] = pooled[b], pooled[a] })

	used := 0
	for k := 0; k < c.rates.Replace && used < len(pooled); k++ {
		p := pooled[used]
		used++
		c.remove(p)

		replacement := c.buildTx(c.senderIndex(p.from), p.tx.Nonce(), int(p.tx.Type()), p.tx.GasFeeCap().Int64())
		c.insert(c.senderIndex(p.from), replacement)
		newHashes = append(newHashes, replacement.Hash())
		c.stats["replace"]++
	}

	for k := 0; k < c.rates.Drop && used < len(pooled); k++ {
		c.remove(pooled[used])
		used++
		c.stats["drop"]++
	}

	for k := 0; k < c.rates.New && c.poolSize() < maxPool; k++ {
		newHashes = append(newHashes, c.addNew())
	}

	c.mine(c.latest().header.Number.Uint64()+1, at, included, froms)
	header := c.latest().header
	c.mu.Unlock()

	c.subs.notify(header, newHashes)
}

func (s *subscribers) notify(header *types.Header, hashes []common.Hash) {
	s.mu.Lock()
	defer s.mu.Unlock()

	for id, n := range s.heads {
		if err := n.Notify(id, header); err != nil {
			delete(s.heads, id)
		}
	}

	for id, n := range s.txs {
		for _, h := range hashes {
			if err := n.Notify(id, h); err != nil {
				delete(s.txs, id)

				break
			}
		}
	}
}

func rpcTx(tx *types.Transaction, from common.Address, b *block, index int) map[string]any {
	raw, err := tx.MarshalJSON()
	if err != nil {
		log.Fatal(err)
	}

	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil {
		log.Fatal(err)
	}

	m["from"] = from
	m["blockHash"] = nil
	m["blockNumber"] = nil
	m["transactionIndex"] = nil

	if tx.Type() >= types.DynamicFeeTxType {
		m["gasPrice"] = (*hexutil.Big)(tx.GasFeeCap())
	}

	if b != nil {
		m["blockHash"] = b.hash
		m["blockNumber"] = (*hexutil.Big)(b.header.Number)
		m["transactionIndex"] = hexutil.Uint64(index)
	}

	return m
}

type ethAPI struct{ c *chain }

func (a *ethAPI) ChainId() hexutil.Uint64 { return hexutil.Uint64(a.c.chainID.Uint64()) }

func (a *ethAPI) BlockNumber() hexutil.Uint64 {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	return hexutil.Uint64(a.c.latest().header.Number.Uint64())
}

func (a *ethAPI) GetTransactionCount(addr common.Address, _ rpc.BlockNumberOrHash) hexutil.Uint64 {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	return hexutil.Uint64(a.c.nonces[addr])
}

func (a *ethAPI) GetTransactionByHash(hash common.Hash) map[string]any {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	if p, ok := a.c.byHash[hash]; ok {
		return rpcTx(p.tx, p.from, nil, 0)
	}

	if m, ok := a.c.mined[hash]; ok {
		return rpcTx(m.tx, m.from, m.block, m.index)
	}

	return nil
}

func (a *ethAPI) GetBlockByNumber(number rpc.BlockNumber, full bool) (map[string]any, error) {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	b := a.c.latest()
	if number >= 0 {
		var ok bool
		if b, ok = a.c.blockByNr[uint64(number)]; !ok {
			return nil, nil
		}
	}

	raw, err := json.Marshal(b.header)
	if err != nil {
		return nil, err
	}

	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil {
		return nil, err
	}

	txs := make([]any, len(b.txs))
	for i, tx := range b.txs {
		if full {
			txs[i] = rpcTx(tx, b.froms[i], b, i)
		} else {
			txs[i] = tx.Hash()
		}
	}

	m["transactions"] = txs
	m["uncles"] = []any{}
	m["withdrawals"] = []any{}

	return m, nil
}

func (a *ethAPI) PendingTransactions() []map[string]any {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	var out []map[string]any

	for _, addr := range a.c.addrs {
		for _, n := range a.c.pendingRun(addr) {
			p := a.c.pool[addr][n]
			out = append(out, rpcTx(p.tx, p.from, nil, 0))
		}
	}

	return out
}

func (a *ethAPI) NewHeads(ctx context.Context) (*rpc.Subscription, error) {
	return a.c.subs.add(ctx, a.c.subs.heads)
}

func (a *ethAPI) NewPendingTransactions(ctx context.Context, _ *bool) (*rpc.Subscription, error) {
	return a.c.subs.add(ctx, a.c.subs.txs)
}

func (s *subscribers) add(ctx context.Context, set map[rpc.ID]*rpc.Notifier) (*rpc.Subscription, error) {
	n, ok := rpc.NotifierFromContext(ctx)
	if !ok {
		return nil, rpc.ErrNotificationsUnsupported
	}

	sub := n.CreateSubscription()

	s.mu.Lock()
	set[sub.ID] = n
	s.mu.Unlock()

	go func() {
		<-sub.Err()
		s.mu.Lock()
		delete(set, sub.ID)
		s.mu.Unlock()
	}()

	return sub, nil
}

type txpoolAPI struct{ c *chain }

func (a *txpoolAPI) sections(addr *common.Address) (map[string]map[string]map[string]any, map[string]map[string]any) {
	content := map[string]map[string]map[string]any{"pending": {}, "queued": {}}
	from := map[string]map[string]any{"pending": {}, "queued": {}}

	for sender, txs := range a.c.pool {
		if addr != nil && sender != *addr {
			continue
		}

		pending := map[uint64]bool{}
		for _, n := range a.c.pendingRun(sender) {
			pending[n] = true
		}

		for n, p := range txs {
			section := "queued"
			if pending[n] {
				section = "pending"
			}

			if content[section][sender.Hex()] == nil {
				content[section][sender.Hex()] = map[string]any{}
			}

			content[section][sender.Hex()][fmt.Sprint(n)] = rpcTx(p.tx, p.from, nil, 0)
			from[section][fmt.Sprint(n)] = rpcTx(p.tx, p.from, nil, 0)
		}
	}

	return content, from
}

func (a *txpoolAPI) Content() map[string]map[string]map[string]any {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	content, _ := a.sections(nil)

	return content
}

func (a *txpoolAPI) ContentFrom(addr common.Address) map[string]map[string]any {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	_, from := a.sections(&addr)

	return from
}

type debugAPI struct{ c *chain }

func (a *debugAPI) StateSize(id rpc.BlockNumberOrHash) (map[string]any, error) {
	a.c.mu.Lock()
	defer a.c.mu.Unlock()

	b := a.c.latest()

	if hash, ok := id.Hash(); ok {
		if b, ok = a.c.blockByH[hash]; !ok {
			return nil, fmt.Errorf("block %s not found", hash.Hex())
		}
	} else if number, ok := id.Number(); ok && number >= 0 {
		if b, ok = a.c.blockByNr[uint64(number)]; !ok {
			return nil, fmt.Errorf("block %d not found", number)
		}
	}

	n := b.header.Number.Uint64()
	q := func(base, per uint64) string { return hexutil.EncodeUint64(base + per*(n%1_000_000)) }

	return map[string]any{
		"accountBytes":         q(18_000_000_000, 1_311),
		"accountTrienodeBytes": q(32_000_000_000, 2_043),
		"accountTrienodes":     q(380_000_000, 17),
		"accounts":             q(330_000_000, 13),
		"blockNumber":          hexutil.EncodeUint64(n),
		"contractCodeBytes":    q(11_000_000_000, 4_096),
		"contractCodes":        q(1_900_000, 3),
		"stateRoot":            b.header.Root,
		"storageBytes":         q(98_000_000_000, 8_191),
		"storageTrienodeBytes": q(142_000_000_000, 9_973),
		"storageTrienodes":     q(1_600_000_000, 97),
		"storages":             q(1_400_000_000, 89),
	}, nil
}

type web3API struct{ version string }

func (a *web3API) ClientVersion() string { return a.version }

type netAPI struct{ c *chain }

func (a *netAPI) Version() string { return a.c.chainID.String() }

func main() {
	addr := flag.String("addr", "127.0.0.1:28545", "listen address for JSON-RPC over HTTP and websocket")
	chainID := flag.Int64("chain-id", 1, "chain ID")
	senders := flag.Int("senders", 48, "number of sending accounts")
	seed := flag.Uint64("seed", 1, "random seed")
	stepEvery := flag.Duration("step", 4*time.Second, "time between pool changes and blocks")
	offset := flag.Duration("offset", 500*time.Millisecond, "step offset from whole multiples of -step")
	startBlock := flag.Uint64("start-block", 24_000_000, "first block number")
	version := flag.String("client-version", "Geth/v1.17.6-stable-0a1b2c3d/linux-amd64/go1.25.4", "web3_clientVersion")
	flag.Parse()

	c := newChain(*seed, *chainID, *senders, *startBlock)

	server := rpc.NewServer()
	for name, api := range map[string]any{
		"eth":    &ethAPI{c: c},
		"txpool": &txpoolAPI{c: c},
		"debug":  &debugAPI{c: c},
		"web3":   &web3API{version: *version},
		"net":    &netAPI{c: c},
	} {
		if err := server.RegisterName(name, api); err != nil {
			log.Fatal(err)
		}
	}

	ws := server.WebsocketHandler([]string{"*"})

	go func() {
		for {
			now := time.Now()
			next := now.Truncate(*stepEvery).Add(*offset)

			for !next.After(now) {
				next = next.Add(*stepEvery)
			}

			time.Sleep(time.Until(next))
			c.step(next)
		}
	}()

	mux := http.NewServeMux()
	mux.HandleFunc("/control", func(w http.ResponseWriter, r *http.Request) {
		c.mu.Lock()
		defer c.mu.Unlock()

		if r.Method == http.MethodPost {
			if err := json.NewDecoder(r.Body).Decode(&c.rates); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)

				return
			}
		}

		queued := 0
		for sender, txs := range c.pool {
			queued += len(txs) - len(c.pendingRun(sender))
		}

		_ = json.NewEncoder(w).Encode(map[string]any{
			"rates": c.rates, "stats": c.stats, "pool": c.poolSize(), "queued": queued,
			"block": c.latest().header.Number.Uint64(),
		})
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		if strings.EqualFold(r.Header.Get("Upgrade"), "websocket") {
			ws.ServeHTTP(w, r)

			return
		}

		c.mu.Lock()
		fail := c.rates.FailRPC
		c.mu.Unlock()

		if fail {
			http.Error(w, "mock execution client failure", http.StatusServiceUnavailable)

			return
		}

		server.ServeHTTP(w, r)
	})

	log.Printf("mock execution client on %s (chain %d, block %d, %d senders)", *addr, *chainID, *startBlock, *senders)

	srv := &http.Server{Addr: *addr, Handler: mux, ReadHeaderTimeout: 10 * time.Second}
	log.Fatal(srv.ListenAndServe())
}

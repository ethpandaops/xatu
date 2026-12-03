package main

import (
	"crypto/ecdsa"
	"crypto/sha256"
	"encoding/binary"
	"encoding/json"
	"math"
	"math/big"
	"math/rand/v2"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/core/types"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/crypto/kzg4844"
	"github.com/holiman/uint256"
)

const (
	gwei          = 1_000_000_000
	blobGas       = 131072
	blobTarget    = 6 * blobGas
	minBlobFee    = 1
	blobFeeUpdate = 5007716
	nEOAs         = 300
	nTokens       = 6
	nNFTs         = 3
	nRouters      = 2
	nVaults       = 20
	nWithdrawals  = 16
)

var (
	selTransfer     = []byte{0xa9, 0x05, 0x9c, 0xbb}
	selTransferFrom = []byte{0x23, 0xb8, 0x72, 0xdd}
	selSwap         = []byte{0x38, 0xed, 0x17, 0x39}
	selDrain        = []byte{0x9e, 0x5f, 0xaf, 0xc1}
	selPost         = []byte{0x3e, 0x5a, 0xa0, 0x82}
	topicTransfer   = crypto.Keccak256Hash([]byte("Transfer(address,address,uint256)"))
	topicSwap       = crypto.Keccak256Hash([]byte("Swap(address,uint256,uint256,uint256,uint256,address)"))
	revertData      = append([]byte{0x08, 0xc3, 0x79, 0xa0}, common.LeftPadBytes([]byte{0x20}, 32)...)
	extraDatas      = [][]byte{
		[]byte("xatu-mock-builder"),
		{},
		common.FromHex("0xd883010e0b846765746888676f312e32322e35856c696e7578"),
		[]byte("beaverbuild.org"),
		[]byte("Titan (titanbuilder.xyz)"),
		[]byte("\U0001F987\U0001F50A"),
	}
)

type account struct {
	balance *uint256.Int
	nonce   uint64
	code    []byte
	storage map[common.Hash]common.Hash
}

type snapshot struct {
	existed bool
	balance *uint256.Int
	nonce   uint64
	code    []byte
	slots   map[common.Hash]common.Hash
}

type logRec struct {
	address common.Address
	topics  []common.Hash
	data    []byte
}

type traceRec struct {
	typ       string
	callType  string
	from      common.Address
	to        common.Address
	value     *uint256.Int
	gas       uint64
	gasUsed   uint64
	input     []byte
	output    []byte
	code      []byte
	err       string
	address   []int
	subtraces int
}

type txRec struct {
	tx           *types.Transaction
	from         common.Address
	index        int
	status       uint64
	gasUsed      uint64
	cumGas       uint64
	effPrice     uint64
	blobGasPrice uint64
	logs         []logRec
	firstLog     int
	traces       []traceRec
	contract     *common.Address
	stateDiff    json.RawMessage
	prestate     json.RawMessage
	fourByte     map[string]uint64
}

type withdrawal struct {
	index, validator uint64
	address          common.Address
	amount           uint64
}

type block struct {
	number        uint64
	hash          common.Hash
	parent        common.Hash
	timestamp     uint64
	miner         common.Address
	gasLimit      uint64
	gasUsed       uint64
	baseFee       uint64
	extra         []byte
	blobGasUsed   uint64
	excessBlobGas uint64
	txs           []*txRec
	withdrawals   []withdrawal
}

type chain struct {
	chainID   *big.Int
	from, to  uint64
	blocks    []*block
	byTxHash  map[common.Hash]*txRec
	txBlock   map[common.Hash]*block
	keys      []*ecdsa.PrivateKey
	eoas      []common.Address
	tokens    []common.Address
	nfts      []common.Address
	routers   []common.Address
	vaults    []common.Address
	validator []common.Address
	state     map[common.Address]*account
	signer    types.Signer
	nftOwner  map[common.Address][]common.Address
}

func h(parts ...any) common.Hash {
	var buf []byte
	for _, p := range parts {
		switch v := p.(type) {
		case string:
			buf = append(buf, v...)
		case uint64:
			buf = binary.BigEndian.AppendUint64(buf, v)
		case int:
			buf = binary.BigEndian.AppendUint64(buf, uint64(v))
		case []byte:
			buf = append(buf, v...)
		}
	}

	return crypto.Keccak256Hash(buf)
}

func addr(parts ...any) common.Address { return common.BytesToAddress(h(parts...).Bytes()) }

func slotFor(key []byte, index uint64) common.Hash {
	return crypto.Keccak256Hash(common.LeftPadBytes(key, 32), common.LeftPadBytes(new(big.Int).SetUint64(index).Bytes(), 32))
}

func bytecode(seed string, n int) []byte {
	out := make([]byte, 0, n)
	for i := 0; len(out) < n; i++ {
		out = append(out, h(seed, i).Bytes()...)
	}

	out = out[:n]
	copy(out, []byte{0x60, 0x80, 0x60, 0x40, 0x52})

	return out
}

func newChain(chainID, from, to uint64, txsPerBlock int) *chain {
	c := &chain{
		chainID:  new(big.Int).SetUint64(chainID),
		from:     from,
		to:       to,
		byTxHash: map[common.Hash]*txRec{},
		txBlock:  map[common.Hash]*block{},
		state:    map[common.Address]*account{},
		nftOwner: map[common.Address][]common.Address{},
	}
	c.signer = types.LatestSignerForChainID(c.chainID)

	for i := range nEOAs {
		key, err := crypto.ToECDSA(h("el-mock-key", i).Bytes())
		if err != nil {
			panic(err)
		}

		c.keys = append(c.keys, key)
		a := crypto.PubkeyToAddress(key.PublicKey)
		c.eoas = append(c.eoas, a)
		bal := new(uint256.Int).Mul(uint256.NewInt(50+uint64(i)%400), uint256.NewInt(1e18))
		c.state[a] = &account{balance: bal, nonce: 100 + uint64(i)*7, storage: map[common.Hash]common.Hash{}}
	}

	r := rand.New(rand.NewPCG(from, 1))

	for i := range nTokens {
		a := addr("token", i)
		c.tokens = append(c.tokens, a)
		acct := &account{balance: uint256.NewInt(0), nonce: 1, code: bytecode("token-code", 1800+i*37), storage: map[common.Hash]common.Hash{}}
		for _, e := range c.eoas {
			if r.IntN(3) > 0 {
				acct.storage[slotFor(e.Bytes(), 0)] = common.BigToHash(new(big.Int).Mul(big.NewInt(int64(1+r.IntN(1_000_000))), big.NewInt(1e15)))
			}
		}

		c.state[a] = acct
	}

	for i := range nNFTs {
		a := addr("nft", i)
		c.nfts = append(c.nfts, a)
		acct := &account{balance: uint256.NewInt(0), nonce: 1, code: bytecode("nft-code", 2400+i*11), storage: map[common.Hash]common.Hash{}}
		owners := make([]common.Address, 500)
		for id := range owners {
			owners[id] = c.eoas[r.IntN(nEOAs)]
			acct.storage[slotFor(new(big.Int).SetUint64(uint64(id)).Bytes(), 2)] = common.BytesToHash(owners[id].Bytes())
		}

		c.nftOwner[a] = owners
		c.state[a] = acct
	}

	for i := range nRouters {
		a := addr("router", i)
		c.routers = append(c.routers, a)
		acct := &account{balance: new(uint256.Int).Mul(uint256.NewInt(5000), uint256.NewInt(1e18)), nonce: 1, code: bytecode("router-code", 4100+i), storage: map[common.Hash]common.Hash{}}
		for _, t := range c.tokens {
			acct.storage[common.BytesToHash(t.Bytes())] = h("reserve", t.Bytes())
		}

		c.state[a] = acct
		for _, t := range c.tokens {
			c.state[t].storage[slotFor(a.Bytes(), 0)] = common.BigToHash(new(big.Int).Mul(big.NewInt(1e9), big.NewInt(1e18)))
		}
	}

	for i := range nVaults {
		a := addr("vault", i)
		c.vaults = append(c.vaults, a)
		c.state[a] = &account{balance: new(uint256.Int).Mul(uint256.NewInt(uint64(1+i)), uint256.NewInt(1e17)), nonce: 1, code: bytecode("vault-code", 300), storage: map[common.Hash]common.Hash{}}
	}

	for i := range 64 {
		c.validator = append(c.validator, addr("withdrawal", i))
	}

	parent := h("el-block", from-1)
	excess := uint64(0)
	prevBlobGas := uint64(0)
	var withdrawalIndex uint64 = from * nWithdrawals

	for n := from; n <= to; n++ {
		excess = max(excess+prevBlobGas, blobTarget) - blobTarget
		b := c.buildBlock(n, parent, excess, txsPerBlock, &withdrawalIndex)
		c.blocks = append(c.blocks, b)
		parent = b.hash
		prevBlobGas = b.blobGasUsed
	}

	return c
}

func (c *chain) block(n uint64) *block {
	if n < c.from || n > c.to {
		return nil
	}

	return c.blocks[n-c.from]
}

func fakeExponential(factor, num, denom uint64) uint64 {
	f, n, d := new(big.Int).SetUint64(factor), new(big.Int).SetUint64(num), new(big.Int).SetUint64(denom)
	output := new(big.Int)
	acc := new(big.Int).Mul(f, d)

	for i := 1; acc.Sign() > 0; i++ {
		output.Add(output, acc)
		acc.Mul(acc, n)
		acc.Div(acc, new(big.Int).Mul(d, big.NewInt(int64(i))))
	}

	return output.Div(output, d).Uint64()
}

type exec struct {
	c     *chain
	pre   map[common.Address]*snapshot
	order []common.Address
}

func (e *exec) acct(a common.Address) *account {
	acct, ok := e.c.state[a]
	if !ok {
		acct = &account{balance: uint256.NewInt(0), storage: map[common.Hash]common.Hash{}}
		e.c.state[a] = acct
	}

	if _, seen := e.pre[a]; !seen {
		e.pre[a] = &snapshot{existed: ok, balance: acct.balance.Clone(), nonce: acct.nonce, code: acct.code, slots: map[common.Hash]common.Hash{}}
		e.order = append(e.order, a)
	}

	return acct
}

func (e *exec) sload(a common.Address, slot common.Hash) common.Hash {
	acct := e.acct(a)
	v := acct.storage[slot]

	if _, seen := e.pre[a].slots[slot]; !seen {
		e.pre[a].slots[slot] = v
	}

	return v
}

func (e *exec) sstore(a common.Address, slot, v common.Hash) {
	e.sload(a, slot)
	e.c.state[a].storage[slot] = v
}

func (e *exec) move(from, to common.Address, v *uint256.Int) {
	src := e.acct(from)
	dst := e.acct(to)

	if src.balance.Lt(v) {
		panic("insufficient balance for value transfer")
	}

	src.balance = new(uint256.Int).Sub(src.balance, v)
	dst.balance = new(uint256.Int).Add(dst.balance, v)
}

func (e *exec) tokenTransfer(token, from, to common.Address, amount *big.Int) bool {
	fromSlot, toSlot := slotFor(from.Bytes(), 0), slotFor(to.Bytes(), 0)
	fromBal := e.sload(token, fromSlot).Big()

	if fromBal.Cmp(amount) < 0 {
		return false
	}

	toBal := e.sload(token, toSlot).Big()
	e.sstore(token, fromSlot, common.BigToHash(new(big.Int).Sub(fromBal, amount)))
	e.sstore(token, toSlot, common.BigToHash(new(big.Int).Add(toBal, amount)))

	return true
}

func hexQ(v uint64) string { return "0x" + new(big.Int).SetUint64(v).Text(16) }

func hexU(v *uint256.Int) string { return v.Hex() }

func delta(existed bool, from, to string) any {
	if !existed {
		return map[string]any{"+": to}
	}

	if from == to {
		return "="
	}

	return map[string]any{"*": map[string]any{"from": from, "to": to}}
}

func (e *exec) diffs() (map[string]any, map[string]any) {
	stateDiff := map[string]any{}
	prestate := map[string]any{}

	for _, a := range e.order {
		snap := e.pre[a]
		post := e.c.state[a]

		pre := map[string]any{"balance": hexU(snap.balance)}
		if snap.nonce != 0 {
			pre["nonce"] = snap.nonce
		}

		if len(snap.code) > 0 {
			pre["code"] = hexBytes(snap.code)
		}

		if len(snap.slots) > 0 {
			slots := map[string]any{}
			for k, v := range snap.slots {
				slots[k.Hex()] = v.Hex()
			}

			pre["storage"] = slots
		}

		prestate[a.Hex()] = pre

		storage := map[string]any{}
		for k, v := range snap.slots {
			if post.storage[k] != v {
				storage[k.Hex()] = delta(snap.existed, v.Hex(), post.storage[k].Hex())
			}
		}

		changed := !snap.existed || !snap.balance.Eq(post.balance) || snap.nonce != post.nonce ||
			string(snap.code) != string(post.code) || len(storage) > 0
		if !changed {
			continue
		}

		stateDiff[a.Hex()] = map[string]any{
			"balance": delta(snap.existed, hexU(snap.balance), hexU(post.balance)),
			"nonce":   delta(snap.existed, hexQ(snap.nonce), hexQ(post.nonce)),
			"code":    delta(snap.existed, hexBytes(snap.code), hexBytes(post.code)),
			"storage": storage,
		}
	}

	return stateDiff, prestate
}

func hexBytes(b []byte) string { return "0x" + common.Bytes2Hex(b) }

func calldataGas(data []byte) uint64 {
	var g uint64
	for _, b := range data {
		if b == 0 {
			g += 4
		} else {
			g += 16
		}
	}

	return g
}

func word(b []byte) []byte { return common.LeftPadBytes(b, 32) }

func (c *chain) buildBlock(n uint64, parent common.Hash, excess uint64, txsPerBlock int, withdrawalIndex *uint64) *block {
	r := rand.New(rand.NewPCG(n, 7))
	b := &block{
		number:        n,
		parent:        parent,
		timestamp:     1_700_000_000 + n*12,
		miner:         addr("builder", n%5),
		gasLimit:      36_000_000,
		baseFee:       uint64(8*gwei + 6*gwei*math.Sin(float64(n)/40) + float64(r.IntN(gwei))),
		extra:         extraDatas[n%uint64(len(extraDatas))],
		excessBlobGas: excess,
	}
	blobFee := fakeExponential(minBlobFee, excess, blobFeeUpdate)

	count := 0
	if n%40 != 17 {
		count = txsPerBlock/2 + r.IntN(txsPerBlock+1)
	}

	usedSenders := map[int]bool{}
	logIndex := 0

	for i := range count {
		s := r.IntN(nEOAs)
		for usedSenders[s] {
			s = (s + 1) % nEOAs
		}

		usedSenders[s] = true
		rec := c.buildTx(r, b, i, s, blobFee, (9*blobGas-b.blobGasUsed)/blobGas)
		rec.firstLog = logIndex
		logIndex += len(rec.logs)
		b.gasUsed += rec.gasUsed
		rec.cumGas = b.gasUsed

		if rec.tx.Type() == types.BlobTxType {
			b.blobGasUsed += rec.tx.BlobGas()
		}

		b.txs = append(b.txs, rec)
	}

	for i := range nWithdrawals {
		w := withdrawal{index: *withdrawalIndex, validator: (*withdrawalIndex * 7919) % 900_000, address: c.validator[(int(n)+i)%len(c.validator)], amount: 15_000_000 + uint64(r.IntN(10_000_000))}
		*withdrawalIndex++
		acct, ok := c.state[w.address]
		if !ok {
			acct = &account{balance: uint256.NewInt(0), storage: map[common.Hash]common.Hash{}}
			c.state[w.address] = acct
		}

		acct.balance = new(uint256.Int).Add(acct.balance, new(uint256.Int).Mul(uint256.NewInt(w.amount), uint256.NewInt(gwei)))
		b.withdrawals = append(b.withdrawals, w)
	}

	var txHashes []byte
	for _, t := range b.txs {
		txHashes = append(txHashes, t.tx.Hash().Bytes()...)
	}

	b.hash = h("el-block", n, parent.Bytes(), txHashes)

	for _, t := range b.txs {
		c.byTxHash[t.tx.Hash()] = t
		c.txBlock[t.tx.Hash()] = b
	}

	return b
}

func (c *chain) buildTx(r *rand.Rand, b *block, index, senderIdx int, blobFee, blobRoom uint64) *txRec {
	sender := c.eoas[senderIdx]
	e := &exec{c: c, pre: map[common.Address]*snapshot{}}
	senderAcct := e.acct(sender)
	e.acct(b.miner)
	nonce := senderAcct.nonce

	rec := &txRec{from: sender, index: index, status: 1, fourByte: map[string]uint64{}}
	tip := uint64(1+r.IntN(200)) * gwei / 100
	feeCap := b.baseFee*2 + tip
	value := uint256.NewInt(0)

	var (
		to         *common.Address
		input      []byte
		gasUsed    uint64
		txType     = byte(types.DynamicFeeTxType)
		accessList types.AccessList
		auths      []types.SetCodeAuthorization
		blobHashes []common.Hash
	)

	other := c.eoas[(senderIdx+1+r.IntN(nEOAs-1))%nEOAs]
	top := traceRec{typ: "call", callType: "call", from: sender, address: []int{}}
	kind := r.IntN(100)
	if kind >= 84 && kind < 88 && blobRoom < 2 {
		kind = 20
	}

	call := func(target common.Address) {
		to = &target
		top.to = target
	}

	switch {
	case kind < 25 || kind >= 92:
		if kind < 15 {
			txType = types.LegacyTxType
		}

		value = new(uint256.Int).Mul(uint256.NewInt(uint64(1+r.IntN(500))), uint256.NewInt(1e14))
		call(other)
		gasUsed = 21000
		if kind >= 92 {
			input = []byte("gm")
			gasUsed += calldataGas(input)
		}

		e.acct(other)
	case kind < 50:
		token := c.tokens[r.IntN(nTokens)]
		amount := new(big.Int).Mul(big.NewInt(int64(1+r.IntN(1000))), big.NewInt(1e15))
		input = append(append(append([]byte{}, selTransfer...), word(other.Bytes())...), word(amount.Bytes())...)
		call(token)
		ok := e.tokenTransfer(token, sender, other, amount)
		gasUsed = 21000 + calldataGas(input) + 12_000 + uint64(r.IntN(20_000))
		top.output = word([]byte{1})
		rec.fourByte[hexBytes(selTransfer)+"-64"]++

		if !ok {
			rec.status = 0
			top.err = "Reverted"
			top.output = revertData
		} else {
			rec.logs = append(rec.logs, logRec{address: token, topics: []common.Hash{topicTransfer, common.BytesToHash(sender.Bytes()), common.BytesToHash(other.Bytes())}, data: word(amount.Bytes())})
		}
	case kind < 58:
		nft := c.nfts[r.IntN(nNFTs)]
		owners := c.nftOwner[nft]
		id := r.IntN(len(owners))
		owner := owners[id]
		input = append(append(append(append([]byte{}, selTransferFrom...), word(owner.Bytes())...), word(other.Bytes())...), word(big.NewInt(int64(id)).Bytes())...)
		call(nft)
		gasUsed = 21000 + calldataGas(input) + 30_000 + uint64(r.IntN(25_000))
		rec.fourByte[hexBytes(selTransferFrom)+"-96"]++

		slot := slotFor(big.NewInt(int64(id)).Bytes(), 2)
		e.sload(nft, slot)
		if owner != sender && r.IntN(4) == 0 {
			rec.status = 0
			top.err = "Reverted"
			top.output = revertData
		} else {
			e.sstore(nft, slot, common.BytesToHash(other.Bytes()))
			owners[id] = other
			rec.logs = append(rec.logs, logRec{address: nft, topics: []common.Hash{topicTransfer, common.BytesToHash(owner.Bytes()), common.BytesToHash(other.Bytes()), common.BigToHash(big.NewInt(int64(id)))}})
		}
	case kind < 72:
		txType = types.AccessListTxType
		router := c.routers[r.IntN(nRouters)]
		token := c.tokens[r.IntN(nTokens)]
		amountIn := new(uint256.Int).Mul(uint256.NewInt(uint64(1+r.IntN(300))), uint256.NewInt(1e14))
		amountOut := new(big.Int).Mul(big.NewInt(int64(1+r.IntN(5000))), big.NewInt(1e15))
		value = amountIn
		input = append(append(append(append([]byte{}, selSwap...), word(amountOut.Bytes())...), word(token.Bytes())...), word(sender.Bytes())...)
		call(router)
		accessList = types.AccessList{{Address: router, StorageKeys: []common.Hash{common.BytesToHash(token.Bytes())}}, {Address: token, StorageKeys: []common.Hash{}}}
		gasUsed = 21000 + calldataGas(input) + 2400*2 + 1900 + 60_000 + uint64(r.IntN(80_000))
		rec.fourByte[hexBytes(selSwap)+"-96"]++
		e.acct(router)

		reserveSlot := common.BytesToHash(token.Bytes())
		e.sstore(router, reserveSlot, h("reserve", e.sload(router, reserveSlot).Bytes()))

		transferInput := append(append(append([]byte{}, selTransfer...), word(sender.Bytes())...), word(amountOut.Bytes())...)
		e.tokenTransfer(token, router, sender, amountOut)
		rec.fourByte[hexBytes(selTransfer)+"-64"]++
		sub := []traceRec{{typ: "call", callType: "call", from: router, to: token, value: uint256.NewInt(0), gas: 80_000, gasUsed: 12_000 + uint64(r.IntN(9000)), input: transferInput, output: word([]byte{1}), address: []int{0}}}
		rec.logs = append(rec.logs, logRec{address: token, topics: []common.Hash{topicTransfer, common.BytesToHash(router.Bytes()), common.BytesToHash(sender.Bytes())}, data: word(amountOut.Bytes())})

		feeTo := c.eoas[(senderIdx+7)%nEOAs]
		fee := new(uint256.Int).Div(amountIn, uint256.NewInt(100))
		sub = append(sub, traceRec{typ: "call", callType: "call", from: router, to: feeTo, value: fee, gas: 2300, gasUsed: 0, input: []byte{}, output: []byte{}, address: []int{1}})
		rec.logs = append(rec.logs, logRec{address: router, topics: []common.Hash{topicSwap, common.BytesToHash(sender.Bytes())}, data: append(append(word(amountIn.Bytes()), word(big.NewInt(0).Bytes())...), append(word(big.NewInt(0).Bytes()), word(amountOut.Bytes())...)...)})

		if r.IntN(5) == 0 {
			rec.logs = append(rec.logs, logRec{address: router, data: word(h("anon", rec.from.Bytes()).Bytes())})
		}

		if r.IntN(6) == 0 {
			vault := c.vaults[r.IntN(nVaults)]
			vaultAcct := e.acct(vault)
			bal := vaultAcct.balance.Clone()
			rec.fourByte[hexBytes(selDrain)+"-0"]++
			sub = append(sub,
				traceRec{typ: "call", callType: "delegatecall", from: router, to: vault, value: uint256.NewInt(0), gas: 50_000, gasUsed: 5000 + uint64(r.IntN(3000)), input: selDrain, output: []byte{}, address: []int{2}, subtraces: 1},
				traceRec{typ: "suicide", from: vault, to: sender, value: bal, address: []int{2, 0}},
			)
			e.move(vault, sender, bal)
		}

		e.move(sender, router, amountIn)
		e.move(router, feeTo, fee)
		top.subtraces = len(sub) - countNested(sub)
		top.output = word(amountOut.Bytes())
		rec.traces = append(rec.traces, sub...)
	case kind < 78:
		initCode := bytecode("init", 200+r.IntN(600))
		runtime := bytecode("runtime", 100+r.IntN(400))
		created := crypto.CreateAddress(sender, nonce)
		input = initCode
		top.typ, top.callType = "create", ""
		top.input = initCode
		top.to = created
		top.code = runtime
		gasUsed = 53000 + calldataGas(initCode) + 200*uint64(len(runtime)) + uint64(r.IntN(30_000))

		ca := e.acct(created)
		ca.nonce = 1
		ca.code = runtime
		slot0 := common.Hash{}
		e.sstore(created, slot0, common.BytesToHash(sender.Bytes()))
		rec.contract = &created
		if r.IntN(3) == 0 {
			child := crypto.CreateAddress(created, 1)
			childCode := bytecode("child", 64+r.IntN(64))
			cc := e.acct(child)
			cc.nonce = 1
			cc.code = childCode
			ca.nonce = 2
			gasUsed += 32000 + 200*uint64(len(childCode))
			rec.traces = append(rec.traces, traceRec{typ: "create", from: created, to: child, value: uint256.NewInt(0), gas: 100_000, gasUsed: 40_000, input: bytecode("child-init", 96), code: childCode, address: []int{0}})
			top.subtraces = 1
		}
	case kind < 84:
		token := c.tokens[r.IntN(nTokens)]
		amount := new(big.Int).Mul(big.NewInt(1e12), big.NewInt(1e18))
		input = append(append(append([]byte{}, selTransfer...), word(other.Bytes())...), word(amount.Bytes())...)
		call(token)
		e.sload(token, slotFor(sender.Bytes(), 0))
		gasUsed = 21000 + calldataGas(input) + 3000 + uint64(r.IntN(2000))
		rec.status = 0
		top.err = "Reverted"
		top.output = revertData
		rec.fourByte[hexBytes(selTransfer)+"-64"]++
	case kind < 88:
		txType = types.BlobTxType
		inbox := addr("rollup-inbox", r.IntN(3))
		call(inbox)
		input = append(append([]byte{}, selPost...), word(big.NewInt(int64(b.number)).Bytes())...)
		gasUsed = 21000 + calldataGas(input) + 9000
		rec.fourByte[hexBytes(selPost)+"-32"]++
		e.acct(inbox)

		for j := range 1 + r.IntN(2) {
			var commitment kzg4844.Commitment
			copy(commitment[:], h("commit", b.number, index, j).Bytes())
			blobHashes = append(blobHashes, kzg4844.CalcBlobHashV1(sha256.New(), &commitment))
		}

		rec.blobGasPrice = blobFee
	default:
		txType = types.SetCodeTxType
		delegate := c.routers[r.IntN(nRouters)]
		call(other)
		input = []byte{}
		authority := r.IntN(nEOAs)
		chainID := uint256.MustFromBig(c.chainID)
		if r.IntN(2) == 0 {
			chainID = new(uint256.Int).Lsh(uint256.NewInt(1), 70)
			chainID.AddUint64(chainID, 5)
		}

		auth, err := types.SignSetCode(c.keys[authority], types.SetCodeAuthorization{ChainID: *chainID, Address: delegate, Nonce: c.state[c.eoas[authority]].nonce})
		if err != nil {
			panic(err)
		}

		auths = append(auths, auth)
		gasUsed = 21000 + 25000

		if chainID.ToBig().Cmp(c.chainID) == 0 && authority != senderIdx {
			aa := e.acct(c.eoas[authority])
			aa.nonce++
			aa.code = append([]byte{0xef, 0x01, 0x00}, delegate.Bytes()...)
		}

		e.acct(other)
	}

	if top.value == nil {
		top.value = value
	}

	if rec.status == 1 && top.typ == "call" && !value.IsZero() && txType != types.AccessListTxType {
		e.move(sender, *to, value)
	}

	effPrice := min(feeCap, b.baseFee+tip)
	if txType == types.LegacyTxType || txType == types.AccessListTxType {
		effPrice = b.baseFee + tip
	}

	gasLimit := gasUsed + gasUsed/5 + uint64(r.IntN(10_000))
	top.gas = gasLimit - 21000 - calldataGas(input)
	if top.typ == "create" {
		top.gas -= 32000
	}

	top.gasUsed = gasUsed - (gasLimit - top.gas)
	if gasUsed < gasLimit-top.gas {
		top.gasUsed = 0
	}

	if top.typ == "call" && top.input == nil {
		top.input = input
	}

	rec.gasUsed = gasUsed
	rec.effPrice = effPrice

	fee := new(uint256.Int).Mul(uint256.NewInt(gasUsed), uint256.NewInt(effPrice))
	if txType == types.BlobTxType {
		fee.Add(fee, new(uint256.Int).Mul(uint256.NewInt(uint64(len(blobHashes))*blobGas), uint256.NewInt(blobFee)))
	}

	senderAcct = e.acct(sender)
	if senderAcct.balance.Lt(fee) {
		panic("sender cannot pay fee")
	}

	senderAcct.balance = new(uint256.Int).Sub(senderAcct.balance, fee)
	senderAcct.nonce++

	if top.typ == "create" {
		e.move(sender, top.to, value)
	}

	miner := e.acct(b.miner)
	miner.balance = new(uint256.Int).Add(miner.balance, new(uint256.Int).Mul(uint256.NewInt(gasUsed), uint256.NewInt(effPrice-b.baseFee)))

	if rec.status == 0 {
		rec.logs = nil
		rec.contract = nil
	}

	var data types.TxData

	switch txType {
	case types.LegacyTxType:
		data = &types.LegacyTx{Nonce: nonce, GasPrice: new(big.Int).SetUint64(effPrice), Gas: gasLimit, To: to, Value: value.ToBig(), Data: input}
	case types.AccessListTxType:
		data = &types.AccessListTx{ChainID: c.chainID, Nonce: nonce, GasPrice: new(big.Int).SetUint64(effPrice), Gas: gasLimit, To: to, Value: value.ToBig(), Data: input, AccessList: accessList}
	case types.DynamicFeeTxType:
		data = &types.DynamicFeeTx{ChainID: c.chainID, Nonce: nonce, GasTipCap: new(big.Int).SetUint64(tip), GasFeeCap: new(big.Int).SetUint64(feeCap), Gas: gasLimit, To: to, Value: value.ToBig(), Data: input}
	case types.BlobTxType:
		data = &types.BlobTx{ChainID: uint256.MustFromBig(c.chainID), Nonce: nonce, GasTipCap: uint256.NewInt(tip), GasFeeCap: uint256.NewInt(feeCap), Gas: gasLimit, To: *to, Value: value, Data: input, BlobFeeCap: uint256.NewInt(blobFee * 3), BlobHashes: blobHashes}
	case types.SetCodeTxType:
		data = &types.SetCodeTx{ChainID: uint256.MustFromBig(c.chainID), Nonce: nonce, GasTipCap: uint256.NewInt(tip), GasFeeCap: uint256.NewInt(feeCap), Gas: gasLimit, To: *to, Value: value, Data: input, AuthList: auths}
	}

	tx, err := types.SignNewTx(c.keys[senderIdx], c.signer, data)
	if err != nil {
		panic(err)
	}

	rec.tx = tx
	rec.traces = append([]traceRec{top}, rec.traces...)
	if rec.status == 0 {
		rec.traces = rec.traces[:1]
		rec.traces[0].subtraces = 0
	}

	stateDiff, prestate := e.diffs()
	rec.stateDiff = mustJSON(stateDiff)
	rec.prestate = mustJSON(prestate)

	return rec
}

func countNested(sub []traceRec) int {
	n := 0
	for _, t := range sub {
		if len(t.address) > 1 {
			n++
		}
	}

	return n
}

func mustJSON(v any) json.RawMessage {
	out, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}

	return out
}

// Command el-rpc-chain serves a synthetic, internally consistent execution-layer
// chain over JSON-RPC for the EL cannon derivers (cryo) and their benchmarks.
package main

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/common/hexutil"
	"github.com/ethereum/go-ethereum/core/types"
)

func main() {
	listen := flag.String("addr", "127.0.0.1:8545", "listen address")
	chainID := flag.Uint64("chain-id", 7011893082, "eth_chainId")
	from := flag.Uint64("from", 10_001_400, "first block served")
	to := flag.Uint64("to", 10_001_650, "last block served (also eth_blockNumber)")
	txs := flag.Int("txs", 60, "average transactions per block")
	flag.Parse()

	start := time.Now()
	c := newChain(*chainID, *from, *to, *txs)
	ntx := 0
	for _, b := range c.blocks {
		ntx += len(b.txs)
	}

	log.Printf("chain ready in %s: blocks %d..%d, %d transactions", time.Since(start), *from, *to, ntx)

	s := &server{c: c}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /", func(w http.ResponseWriter, _ *http.Request) { _, _ = w.Write([]byte("ok\n")) })
	mux.HandleFunc("GET /stats", s.stats)
	mux.HandleFunc("POST /", s.rpc)
	log.Fatal(http.ListenAndServe(*listen, mux))
}

type server struct {
	c     *chain
	calls sync.Map
}

type request struct {
	ID     json.RawMessage   `json:"id"`
	Method string            `json:"method"`
	Params []json.RawMessage `json:"params"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

func (s *server) stats(w http.ResponseWriter, _ *http.Request) {
	out := map[string]int64{}
	s.calls.Range(func(k, v any) bool {
		out[k.(string)] = v.(*atomic.Int64).Load()
		return true
	})

	_ = json.NewEncoder(w).Encode(out)
}

func (s *server) count(method string) {
	v, _ := s.calls.LoadOrStore(method, new(atomic.Int64))
	v.(*atomic.Int64).Add(1)
}

func marshal(v any) (json.RawMessage, *rpcError) {
	out, err := json.Marshal(v)
	if err != nil {
		return nil, &rpcError{-32603, err.Error()}
	}

	return out, nil
}

func (s *server) rpc(w http.ResponseWriter, r *http.Request) {
	var raw json.RawMessage
	if err := json.NewDecoder(r.Body).Decode(&raw); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}

	w.Header().Set("Content-Type", "application/json")

	if bytes.HasPrefix(bytes.TrimSpace(raw), []byte("[")) {
		var reqs []request
		if err := json.Unmarshal(raw, &reqs); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}

		out := make([]json.RawMessage, len(reqs))
		for i := range reqs {
			out[i] = s.handle(&reqs[i])
		}

		_ = json.NewEncoder(w).Encode(out)

		return
	}

	var req request
	if err := json.Unmarshal(raw, &req); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}

	_, _ = w.Write(s.handle(&req))
}

func (s *server) handle(req *request) json.RawMessage {
	s.count(req.Method)

	result, rerr := s.dispatch(req)

	var buf bytes.Buffer
	buf.WriteString(`{"jsonrpc":"2.0","id":`)
	if len(req.ID) == 0 {
		buf.WriteString("null")
	} else {
		buf.Write(req.ID)
	}

	if rerr != nil {
		e, _ := json.Marshal(rerr)
		buf.WriteString(`,"error":`)
		buf.Write(e)
	} else {
		buf.WriteString(`,"result":`)
		buf.Write(result)
	}

	buf.WriteString("}")

	return buf.Bytes()
}

func param[T any](req *request, i int) (T, error) {
	var v T
	if i >= len(req.Params) {
		return v, fmt.Errorf("missing param %d", i)
	}

	return v, json.Unmarshal(req.Params[i], &v)
}

func (s *server) blockParam(req *request) (*block, *rpcError) {
	tag, err := param[string](req, 0)
	if err != nil {
		return nil, &rpcError{-32602, err.Error()}
	}

	n, perr := s.number(tag)
	if perr != nil {
		return nil, perr
	}

	return s.c.block(n), nil
}

func (s *server) number(tag string) (uint64, *rpcError) {
	switch tag {
	case "latest", "safe", "finalized", "pending", "":
		return s.c.to, nil
	case "earliest":
		return s.c.from, nil
	}

	n, err := strconv.ParseUint(strings.TrimPrefix(tag, "0x"), 16, 64)
	if err != nil {
		return 0, &rpcError{-32602, "invalid block number " + tag}
	}

	return n, nil
}

func render(f func() any) json.RawMessage {
	return mustJSON(f())
}

var null = json.RawMessage("null")

func missing(n uint64) *rpcError {
	return &rpcError{-32000, fmt.Sprintf("block #%d not found", n)}
}

func (s *server) dispatch(req *request) (json.RawMessage, *rpcError) {
	switch req.Method {
	case "eth_chainId":
		return marshal(hexQ(s.c.chainID.Uint64()))
	case "net_version":
		return marshal(s.c.chainID.String())
	case "web3_clientVersion":
		return marshal("el-rpc-chain/v1.0.0-mock")
	case "eth_blockNumber":
		return marshal(hexQ(s.c.to))
	case "eth_getBlockByNumber", "eth_getBlockByHash":
		var b *block
		if req.Method == "eth_getBlockByHash" {
			hash, err := param[common.Hash](req, 0)
			if err != nil {
				return nil, &rpcError{-32602, err.Error()}
			}

			b = s.blockByHash(hash)
		} else {
			var rerr *rpcError
			if b, rerr = s.blockParam(req); rerr != nil {
				return nil, rerr
			}
		}

		full, _ := param[bool](req, 1)
		if b == nil {
			return null, nil
		}

		return render(func() any { return s.blockJSON(b, full) }), nil
	case "eth_getBlockReceipts":
		b, rerr := s.blockParam(req)
		if rerr != nil {
			return nil, rerr
		}

		if b == nil {
			return null, nil
		}

		return render(func() any {
			out := make([]any, len(b.txs))
			for i, t := range b.txs {
				out[i] = s.receiptJSON(b, t)
			}

			return out
		}), nil
	case "eth_getTransactionReceipt", "eth_getTransactionByHash":
		hash, err := param[common.Hash](req, 0)
		if err != nil {
			return nil, &rpcError{-32602, err.Error()}
		}

		t, ok := s.c.byTxHash[hash]
		if !ok {
			return null, nil
		}

		if req.Method == "eth_getTransactionReceipt" {
			return marshal(s.receiptJSON(s.c.txBlock[hash], t))
		}

		return marshal(s.txJSON(s.c.txBlock[hash], t))
	case "eth_getLogs":
		return s.getLogs(req)
	case "trace_block":
		b, rerr := s.blockParam(req)
		if rerr != nil {
			return nil, rerr
		}

		if b == nil {
			return null, nil
		}

		return render(func() any { return s.tracesJSON(b) }), nil
	case "trace_replayBlockTransactions":
		b, rerr := s.blockParam(req)
		if rerr != nil {
			return nil, rerr
		}

		if b == nil {
			return nil, missing(0)
		}

		kinds, _ := param[[]string](req, 1)
		if len(kinds) != 1 || kinds[0] != "stateDiff" {
			return nil, &rpcError{-32602, "only [\"stateDiff\"] is served"}
		}

		return render(func() any {
			out := make([]any, len(b.txs))
			for i, t := range b.txs {
				out[i] = map[string]any{
					"output":          hexBytes(t.traces[0].output),
					"stateDiff":       t.stateDiff,
					"trace":           []any{},
					"vmTrace":         nil,
					"transactionHash": t.tx.Hash(),
				}
			}

			return out
		}), nil
	case "debug_traceBlockByNumber":
		b, rerr := s.blockParam(req)
		if rerr != nil {
			return nil, rerr
		}

		opts, _ := param[struct {
			Tracer string `json:"tracer"`
		}](req, 1)

		if b == nil {
			return nil, missing(0)
		}

		if b.number == 0 {
			return nil, &rpcError{-32000, "genesis is not traceable"}
		}

		switch opts.Tracer {
		case "prestateTracer", "4byteTracer":
		default:
			return nil, &rpcError{-32602, "tracer not served: " + opts.Tracer}
		}

		return render(func() any {
			out := make([]any, len(b.txs))
			for i, t := range b.txs {
				var result any = t.prestate
				if opts.Tracer == "4byteTracer" {
					result = t.fourByte
				}

				out[i] = map[string]any{"txHash": t.tx.Hash(), "result": result}
			}

			return out
		}), nil
	}

	return nil, &rpcError{-32601, "the method " + req.Method + " does not exist/is not available"}
}

func (s *server) blockByHash(hash common.Hash) *block {
	for _, b := range s.c.blocks {
		if b.hash == hash {
			return b
		}
	}

	return nil
}

func blockBloom(b *block) types.Bloom {
	var bloom types.Bloom
	for _, t := range b.txs {
		for _, l := range t.logs {
			bloom.Add(l.address.Bytes())
			for _, topic := range l.topics {
				bloom.Add(topic.Bytes())
			}
		}
	}

	return bloom
}

func (s *server) blockJSON(b *block, full bool) map[string]any {
	txs := make([]any, len(b.txs))
	for i, t := range b.txs {
		if full {
			txs[i] = s.txJSON(b, t)
		} else {
			txs[i] = t.tx.Hash()
		}
	}

	withdrawals := make([]any, len(b.withdrawals))
	for i, w := range b.withdrawals {
		withdrawals[i] = map[string]any{
			"index":          hexQ(w.index),
			"validatorIndex": hexQ(w.validator),
			"address":        w.address,
			"amount":         hexQ(w.amount),
		}
	}

	size := 1200 + 180*len(b.txs)

	return map[string]any{
		"hash":                  b.hash,
		"parentHash":            b.parent,
		"sha3Uncles":            types.EmptyUncleHash,
		"miner":                 b.miner,
		"stateRoot":             h("el-state", b.number),
		"transactionsRoot":      h("el-txroot", b.number),
		"receiptsRoot":          h("el-receipts", b.number),
		"logsBloom":             hexutil.Bytes(blockBloom(b).Bytes()),
		"difficulty":            "0x0",
		"totalDifficulty":       "0xc70d815d562d3cfa955",
		"number":                hexQ(b.number),
		"gasLimit":              hexQ(b.gasLimit),
		"gasUsed":               hexQ(b.gasUsed),
		"timestamp":             hexQ(b.timestamp),
		"extraData":             hexutil.Bytes(b.extra),
		"mixHash":               h("prev-randao", b.number),
		"nonce":                 "0x0000000000000000",
		"baseFeePerGas":         hexQ(b.baseFee),
		"withdrawalsRoot":       h("el-withdrawals", b.number),
		"blobGasUsed":           hexQ(b.blobGasUsed),
		"excessBlobGas":         hexQ(b.excessBlobGas),
		"parentBeaconBlockRoot": h("beacon-root", b.number),
		"requestsHash":          h("requests", b.number),
		"size":                  hexQ(uint64(size)),
		"uncles":                []any{},
		"transactions":          txs,
		"withdrawals":           withdrawals,
	}
}

func (s *server) txJSON(b *block, t *txRec) map[string]any {
	raw, err := t.tx.MarshalJSON()
	if err != nil {
		panic(err)
	}

	out := map[string]any{}
	if err := json.Unmarshal(raw, &out); err != nil {
		panic(err)
	}

	for k, v := range out {
		if v == nil {
			delete(out, k)
		}
	}

	out["blockHash"] = b.hash
	out["blockNumber"] = hexQ(b.number)
	out["blockTimestamp"] = hexQ(b.timestamp)
	out["transactionIndex"] = hexQ(uint64(t.index))
	out["from"] = t.from
	out["gasPrice"] = hexQ(t.effPrice)

	return out
}

func (s *server) logJSON(b *block, t *txRec, i int, l logRec) map[string]any {
	topics := l.topics
	if topics == nil {
		topics = []common.Hash{}
	}

	return map[string]any{
		"address":          l.address,
		"topics":           topics,
		"data":             hexutil.Bytes(l.data),
		"blockNumber":      hexQ(b.number),
		"blockHash":        b.hash,
		"blockTimestamp":   hexQ(b.timestamp),
		"transactionHash":  t.tx.Hash(),
		"transactionIndex": hexQ(uint64(t.index)),
		"logIndex":         hexQ(uint64(t.firstLog + i)),
		"removed":          false,
	}
}

func (s *server) receiptJSON(b *block, t *txRec) map[string]any {
	logs := make([]any, len(t.logs))

	var bloom types.Bloom
	for i, l := range t.logs {
		logs[i] = s.logJSON(b, t, i, l)
		bloom.Add(l.address.Bytes())
		for _, topic := range l.topics {
			bloom.Add(topic.Bytes())
		}
	}

	out := map[string]any{
		"type":              hexQ(uint64(t.tx.Type())),
		"status":            hexQ(t.status),
		"cumulativeGasUsed": hexQ(t.cumGas),
		"logs":              logs,
		"logsBloom":         hexutil.Bytes(bloom.Bytes()),
		"transactionHash":   t.tx.Hash(),
		"transactionIndex":  hexQ(uint64(t.index)),
		"blockHash":         b.hash,
		"blockNumber":       hexQ(b.number),
		"gasUsed":           hexQ(t.gasUsed),
		"effectiveGasPrice": hexQ(t.effPrice),
		"from":              t.from,
		"to":                t.tx.To(),
		"contractAddress":   t.contract,
	}

	if t.tx.Type() == types.BlobTxType {
		out["blobGasUsed"] = hexQ(t.tx.BlobGas())
		out["blobGasPrice"] = hexQ(t.blobGasPrice)
	}

	return out
}

func (s *server) tracesJSON(b *block) []any {
	var out []any

	for _, t := range b.txs {
		for _, tr := range t.traces {
			entry := map[string]any{
				"blockHash":           b.hash,
				"blockNumber":         b.number,
				"transactionHash":     t.tx.Hash(),
				"transactionPosition": t.index,
				"subtraces":           tr.subtraces,
				"traceAddress":        tr.address,
				"type":                tr.typ,
			}

			switch tr.typ {
			case "call":
				entry["action"] = map[string]any{
					"from":     tr.from,
					"callType": tr.callType,
					"gas":      hexQ(tr.gas),
					"input":    hexBytes(tr.input),
					"to":       tr.to,
					"value":    hexU(tr.value),
				}
				if tr.err == "" {
					entry["result"] = map[string]any{"gasUsed": hexQ(tr.gasUsed), "output": hexBytes(tr.output)}
				}
			case "create":
				entry["action"] = map[string]any{
					"from":           tr.from,
					"gas":            hexQ(tr.gas),
					"init":           hexBytes(tr.input),
					"value":          hexU(tr.value),
					"creationMethod": "create",
				}
				if tr.err == "" {
					entry["result"] = map[string]any{"address": tr.to, "code": hexBytes(tr.code), "gasUsed": hexQ(tr.gasUsed)}
				}
			case "suicide":
				entry["action"] = map[string]any{
					"address":       tr.from,
					"refundAddress": tr.to,
					"balance":       hexU(tr.value),
				}
				entry["result"] = nil
			}

			if tr.err != "" {
				entry["error"] = tr.err
			}

			out = append(out, entry)
		}
	}

	if out == nil {
		out = []any{}
	}

	return out
}

type logFilter struct {
	FromBlock string            `json:"fromBlock"`
	ToBlock   string            `json:"toBlock"`
	BlockHash *common.Hash      `json:"blockHash"`
	Address   json.RawMessage   `json:"address"`
	Topics    []json.RawMessage `json:"topics"`
}

func hashSet(raw json.RawMessage) (map[common.Hash]bool, error) {
	if len(raw) == 0 || string(raw) == "null" {
		return nil, nil
	}

	var many []common.Hash
	if raw[0] == '[' {
		if err := json.Unmarshal(raw, &many); err != nil {
			return nil, err
		}
	} else {
		var one common.Hash
		if err := json.Unmarshal(raw, &one); err != nil {
			return nil, err
		}

		many = []common.Hash{one}
	}

	set := map[common.Hash]bool{}
	for _, v := range many {
		set[v] = true
	}

	return set, nil
}

func (s *server) getLogs(req *request) (json.RawMessage, *rpcError) {
	f, err := param[logFilter](req, 0)
	if err != nil {
		return nil, &rpcError{-32602, err.Error()}
	}

	var blocks []*block

	if f.BlockHash != nil {
		if b := s.blockByHash(*f.BlockHash); b != nil {
			blocks = append(blocks, b)
		}
	} else {
		from, rerr := s.number(f.FromBlock)
		if rerr != nil {
			return nil, rerr
		}

		to, rerr := s.number(f.ToBlock)
		if rerr != nil {
			return nil, rerr
		}

		for n := from; n <= to; n++ {
			b := s.c.block(n)
			if b == nil {
				return nil, missing(n)
			}

			blocks = append(blocks, b)
		}
	}

	var addrs map[common.Address]bool
	if len(f.Address) > 0 && string(f.Address) != "null" {
		var many []common.Address
		if f.Address[0] == '[' {
			if err := json.Unmarshal(f.Address, &many); err != nil {
				return nil, &rpcError{-32602, err.Error()}
			}
		} else {
			var one common.Address
			if err := json.Unmarshal(f.Address, &one); err != nil {
				return nil, &rpcError{-32602, err.Error()}
			}

			many = []common.Address{one}
		}

		addrs = map[common.Address]bool{}
		for _, a := range many {
			addrs[a] = true
		}
	}

	topics := make([]map[common.Hash]bool, len(f.Topics))
	for i, raw := range f.Topics {
		if topics[i], err = hashSet(raw); err != nil {
			return nil, &rpcError{-32602, err.Error()}
		}
	}

	out := []any{}

	for _, b := range blocks {
		for _, t := range b.txs {
		next:
			for i, l := range t.logs {
				if addrs != nil && !addrs[l.address] {
					continue
				}

				for j, set := range topics {
					if set == nil {
						continue
					}

					if j >= len(l.topics) || !set[l.topics[j]] {
						continue next
					}
				}

				out = append(out, s.logJSON(b, t, i, l))
			}
		}
	}

	return marshal(out)
}

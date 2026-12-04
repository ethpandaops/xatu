// Package frametx decodes EIP-8141 frame transactions (type 0x06), which go-ethereum cannot decode.
//
// Two encodings are decoded, told apart by their field count. Both carry EIP-8250 keyed nonces, which
// replace nonce with nonce_keys and nonce_seq.
//
// The signature-list encoding is bogota-devnet-2's: EIP-8141 at commit f1bcca1b with EIP-8250 at
// commit 1a086d5c. Its hash is keccak256(0x06 || payload).
// https://github.com/ethereum/EIPs/blob/f1bcca1b56ee91fe115d2a8d8fd731fd6ca38bb3/EIPS/eip-8141.md
// https://github.com/ethereum/EIPs/blob/1a086d5c67cdcf3a134cc571eb4bb4b9bed6fb02/EIPS/eip-8250.md
//
// The proof-frame encoding is bogota-devnet-3's: EIP-8141 with PROOF frames (EIPs pull request 12714 at
// commit 75fa26cc, where PROOF is mode 3) with EIP-8250 at the same commit. It drops the signature
// list, carries signatures and other proofs in PROOF frames, and is identified by a hash that binds
// the signature hash to the proofs. In the signature-list encoding mode 3 is EIP-7906's ASSERT, so
// only the proof-frame encoding treats it as PROOF.
// https://github.com/lightclient/EIPs/blob/75fa26cc90d42dbb34e34fa69e7363ae7cc4c7e0/EIPS/eip-8141.md
// https://github.com/lightclient/EIPs/blob/75fa26cc90d42dbb34e34fa69e7363ae7cc4c7e0/EIPS/eip-8250.md
package frametx

import (
	"errors"
	"fmt"
	"math/big"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/rlp"
)

// TxType is the EIP-2718 type byte of a frame transaction.
const TxType = 0x06

const (
	intrinsicCost          = 12000
	perFrameCost           = 475
	txValueCost            = 6000
	standardTokenCost      = 4
	totalCostFloorPerToken = 16
	gasPerBlob             = 131072
	keyedNonceAccessCost   = 12100 // COLD_STORAGE_ACCESS + STORAGE_WRITE
	maxNonceSeq            = ^uint64(0)

	schemeArbitrary = 0
	schemeSecp256k1 = 1
	schemeP256      = 2

	modeProof       = 3
	proofCommitFlag = 0x8
	proofClaimSize  = 64 // key (32) || msg (32)

	signatureListFields = 8
	proofFrameFields    = 7
)

// Transaction is a decoded frame transaction, in the signature-list encoding
// [chain_id, nonce_keys, nonce_seq, sender, frames, signatures, fees, blob_versioned_hashes]
// or the proof-frame encoding, which has no signatures and leaves Signatures empty.
type Transaction struct {
	ChainID *big.Int
	// NonceKeys selects keyed nonce domains; empty selects the sender's account nonce.
	NonceKeys           []*big.Int
	NonceSeq            uint64
	Sender              common.Address
	Frames              []Frame
	Signatures          []Signature
	Fees                Fees
	BlobVersionedHashes []common.Hash

	// Hash is the transaction hash: keccak256(0x06 || payload) in the signature-list encoding, the
	// identifying hash in the proof-frame encoding.
	Hash common.Hash `rlp:"-"`
	// Size is the length of the typed envelope, without any blob sidecar.
	Size uint64 `rlp:"-"`
	// Blobs holds the sidecar blobs when the transaction came in the EIP-7594 network wrapper.
	Blobs [][]byte `rlp:"-"`

	proofFrames bool
}

// proofFrameTransaction is the proof-frame encoding:
// [chain_id, nonce_keys, nonce_seq, sender, frames, fees, blob_versioned_hashes].
type proofFrameTransaction struct {
	ChainID             *big.Int
	NonceKeys           []*big.Int
	NonceSeq            uint64
	Sender              common.Address
	Frames              []Frame
	Fees                Fees
	BlobVersionedHashes []common.Hash
}

// Frame is [mode, flags, target, limits, value, data].
type Frame struct {
	Mode   uint64
	Flags  uint64
	Target []byte // empty means no target
	Limits Limits
	Value  *big.Int
	Data   []byte
}

// Limits is a frame's [execution, state] gas limits.
type Limits struct {
	Execution uint64
	State     uint64
}

// Signature is [scheme, signer, msg, signature].
type Signature struct {
	Scheme    uint64
	Signer    []byte
	Msg       []byte
	Signature []byte
}

// Fees is [max_fee, max_priority_fee_per_gas]; max_fee is a total wei budget, not a per-gas cap.
type Fees struct {
	MaxFee               *big.Int
	MaxPriorityFeePerGas *big.Int
}

// networkWrapper is the PooledTransactions form of a blob-carrying frame transaction:
// [tx_payload_body, wrapper_version, blobs, commitments, cell_proofs].
type networkWrapper struct {
	Payload     rlp.RawValue
	Version     uint64
	Blobs       [][]byte
	Commitments [][]byte
	CellProofs  [][]byte
}

// Decode decodes a typed frame transaction envelope, in its plain form or in the network wrapper.
func Decode(raw []byte) (*Transaction, error) {
	if len(raw) == 0 || raw[0] != TxType {
		return nil, errors.New("not a frame transaction")
	}

	// Trailing bytes are rejected by rlp.DecodeBytes below.
	elems, _, err := rlp.SplitList(raw[1:])
	if err != nil {
		return nil, fmt.Errorf("frame transaction is not an RLP list: %w", err)
	}

	payload := raw[1:]

	var blobs [][]byte

	// The plain payload starts with chain_id, a string; the wrapper starts with the payload, a list.
	if kind, _, _, splitErr := rlp.Split(elems); splitErr == nil && kind == rlp.List {
		var wrapper networkWrapper
		if err = rlp.DecodeBytes(payload, &wrapper); err != nil {
			return nil, fmt.Errorf("decoding frame transaction network wrapper: %w", err)
		}

		payload, blobs = wrapper.Payload, wrapper.Blobs
	}

	fields, _, err := rlp.SplitList(payload)
	if err != nil {
		return nil, fmt.Errorf("frame transaction payload is not an RLP list: %w", err)
	}

	count, err := rlp.CountValues(fields)
	if err != nil {
		return nil, fmt.Errorf("frame transaction payload: %w", err)
	}

	tx := new(Transaction)

	switch count {
	case signatureListFields:
		if err = rlp.DecodeBytes(payload, tx); err != nil {
			return nil, fmt.Errorf("decoding frame transaction: %w", err)
		}

		tx.Hash = crypto.Keccak256Hash([]byte{TxType}, payload)
	case proofFrameFields:
		var proofTx proofFrameTransaction
		if err = rlp.DecodeBytes(payload, &proofTx); err != nil {
			return nil, fmt.Errorf("decoding frame transaction: %w", err)
		}

		tx = &Transaction{
			ChainID:             proofTx.ChainID,
			NonceKeys:           proofTx.NonceKeys,
			NonceSeq:            proofTx.NonceSeq,
			Sender:              proofTx.Sender,
			Frames:              proofTx.Frames,
			Fees:                proofTx.Fees,
			BlobVersionedHashes: proofTx.BlobVersionedHashes,
			proofFrames:         true,
		}

		if tx.Hash, err = identifyingHash(payload); err != nil {
			return nil, err
		}
	default:
		return nil, fmt.Errorf("frame transaction has %d fields", count)
	}

	if len(tx.Frames) == 0 || tx.Fees.MaxFee == nil || tx.Fees.MaxPriorityFeePerGas == nil {
		return nil, errors.New("frame transaction has no frames or fees")
	}

	tx.Size = uint64(1 + len(payload))
	tx.Blobs = blobs

	return tx, nil
}

// identifyingHash is a proof-frame transaction's hash:
// keccak256(0x06 || rlp([signature_hash, keccak256(proof digests in frame order)])).
// The signature hash is keccak256(0x06 || payload) with each PROOF frame's data replaced by
// rlp([claim, len(proof)]), plus keccak256(proof) when the frame sets PROOF_COMMIT_FLAG.
func identifyingHash(payload []byte) (common.Hash, error) {
	var fields []rlp.RawValue
	if err := rlp.DecodeBytes(payload, &fields); err != nil {
		return common.Hash{}, fmt.Errorf("decoding frame transaction fields: %w", err)
	}

	framesIndex := len(fields) - 3 // frames, fees, blob_versioned_hashes end the payload

	var frames []rlp.RawValue
	if err := rlp.DecodeBytes(fields[framesIndex], &frames); err != nil {
		return common.Hash{}, fmt.Errorf("decoding frames: %w", err)
	}

	var digests []byte

	for i, raw := range frames {
		var frame Frame
		if err := rlp.DecodeBytes(raw, &frame); err != nil {
			return common.Hash{}, fmt.Errorf("decoding frame %d: %w", i, err)
		}

		if frame.Mode != modeProof {
			continue
		}

		if len(frame.Data) < proofClaimSize {
			return common.Hash{}, fmt.Errorf("proof frame %d has %d data bytes", i, len(frame.Data))
		}

		proof := frame.Data[proofClaimSize:]
		digest := crypto.Keccak256(proof)
		digests = append(digests, digest...)

		elidedData := []any{frame.Data[:proofClaimSize], uint64(len(proof))}
		if frame.Flags&proofCommitFlag != 0 {
			elidedData = append(elidedData, digest)
		}

		var frameFields []rlp.RawValue
		if err := rlp.DecodeBytes(raw, &frameFields); err != nil {
			return common.Hash{}, fmt.Errorf("decoding frame %d fields: %w", i, err)
		}

		encodedData, err := rlp.EncodeToBytes(elidedData)
		if err != nil {
			return common.Hash{}, err
		}

		frameFields[len(frameFields)-1] = encodedData

		if frames[i], err = rlp.EncodeToBytes(frameFields); err != nil {
			return common.Hash{}, err
		}
	}

	encodedFrames, err := rlp.EncodeToBytes(frames)
	if err != nil {
		return common.Hash{}, err
	}

	fields[framesIndex] = encodedFrames

	elided, err := rlp.EncodeToBytes(fields)
	if err != nil {
		return common.Hash{}, err
	}

	preimage, err := rlp.EncodeToBytes([]common.Hash{
		crypto.Keccak256Hash([]byte{TxType}, elided),
		crypto.Keccak256Hash(digests),
	})
	if err != nil {
		return common.Hash{}, err
	}

	return crypto.Keccak256Hash([]byte{TxType}, preimage), nil
}

// BlobGas is the transaction's blob gas: GAS_PER_BLOB per versioned hash.
func (tx *Transaction) BlobGas() uint64 {
	return uint64(len(tx.BlobVersionedHashes)) * gasPerBlob
}

// MaxGas is the transaction's total gas limit, max_gas in the EIP, derived from its fields alone.
func (tx *Transaction) MaxGas() (uint64, error) {
	// EIP-8250 prices the nonce fields as data, except nonce_seq on single-use keys.
	nonceData, err := rlp.EncodeToBytes(tx.NonceKeys)
	if err != nil {
		return 0, err
	}

	if len(tx.NonceKeys) == 0 || tx.NonceSeq != maxNonceSeq {
		seq, err := rlp.EncodeToBytes(tx.NonceSeq)
		if err != nil {
			return 0, err
		}

		nonceData = append(nonceData, seq...)
	}

	var (
		frames       = uint64(len(tx.Frames))
		keyedNonces  = uint64(len(tx.NonceKeys)) * keyedNonceAccessCost
		verification uint64
		valueCost    uint64
		frameLimits  uint64
		stateLimits  uint64
		dataCost     = standardTokenCost * tokens(nonceData)
		floorCount   = floorTokens(nonceData)
	)

	for _, sig := range tx.Signatures {
		switch sig.Scheme {
		case schemeSecp256k1:
			verification += 2800
		case schemeP256:
			verification += 6700
		case schemeArbitrary:
			verification += 100
		default:
			return 0, fmt.Errorf("unknown signature scheme %d", sig.Scheme)
		}

		// Signature bytes elided from the signature hash (empty msg) are priced as all non-zero.
		sigTokens := tokens(sig.Signature)
		if len(sig.Msg) == 0 {
			sigTokens = floorTokens(sig.Signature)
		}

		dataCost += standardTokenCost * (tokens(sig.Signer) + tokens(sig.Msg) + sigTokens)
		floorCount += floorTokens(sig.Signer) + floorTokens(sig.Msg) + floorTokens(sig.Signature)
	}

	for _, frame := range tx.Frames {
		if frame.Value != nil && frame.Value.Sign() > 0 && len(frame.Target) != 0 &&
			common.BytesToAddress(frame.Target) != tx.Sender {
			valueCost += txValueCost
		}

		limits := frame.Limits.Execution + frame.Limits.State
		if limits < frame.Limits.Execution || frameLimits+limits < frameLimits {
			return 0, errors.New("frame gas limits overflow")
		}

		frameLimits += limits
		stateLimits += frame.Limits.State
		dataCost += standardTokenCost * frameDataTokens(&frame, tx.proofFrames)
		floorCount += floorTokens(frame.Data)
	}

	base := intrinsicCost + frames*perFrameCost + verification + valueCost + keyedNonces
	standard := base + dataCost + frameLimits
	floor := base + totalCostFloorPerToken*floorCount + stateLimits

	if standard < frameLimits {
		return 0, errors.New("gas limit overflow")
	}

	return max(standard, floor), nil
}

// GasPrice is the per-gas price the transaction pays (the GASPRICE opcode value) at baseFee:
// base_fee + min(max_priority_fee_per_gas * max_gas, max_fee - max_gas * base_fee) // max_gas.
// It needs the blob base fee when the transaction carries blobs, so those are rejected.
func (tx *Transaction) GasPrice(baseFee *big.Int) (*big.Int, error) {
	if len(tx.BlobVersionedHashes) > 0 {
		return nil, errors.New("gas price of a blob-carrying frame transaction needs the blob base fee")
	}

	maxGas, err := tx.MaxGas()
	if err != nil {
		return nil, err
	}

	if maxGas == 0 {
		return nil, errors.New("frame transaction has zero gas")
	}

	gas := new(big.Int).SetUint64(maxGas)
	budget := new(big.Int).Sub(tx.Fees.MaxFee, new(big.Int).Mul(gas, baseFee))

	if budget.Sign() < 0 {
		return nil, errors.New("frame transaction max fee is below the required fee")
	}

	priority := new(big.Int).Mul(tx.Fees.MaxPriorityFeePerGas, gas)
	if priority.Cmp(budget) > 0 {
		priority = budget
	}

	return priority.Div(priority, gas).Add(priority, baseFee), nil
}

// tokens is EIP-7976's weighted token count: zero bytes count one, other bytes four.
func tokens(data []byte) uint64 {
	n := uint64(0)

	for _, b := range data {
		if b == 0 {
			n++
		} else {
			n += 4
		}
	}

	return n
}

// frameDataTokens prices a frame's data. A PROOF frame's proof is elided from the signature hash,
// which commits only to its length, so it is priced as if every byte were non-zero.
func frameDataTokens(frame *Frame, proofFrames bool) uint64 {
	if !proofFrames || frame.Mode != modeProof || len(frame.Data) < proofClaimSize {
		return tokens(frame.Data)
	}

	return tokens(frame.Data[:proofClaimSize]) + floorTokens(frame.Data[proofClaimSize:])
}

// floorTokens counts every byte as four tokens.
func floorTokens(data []byte) uint64 {
	return uint64(len(data)) * 4
}

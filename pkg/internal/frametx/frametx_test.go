package frametx

import (
	"encoding/json"
	"math/big"
	"os"
	"testing"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/common/hexutil"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

// keyedProofFrameTx is a proof-frame transaction with nonce keys [5, 9] and nonce_seq 3, a committed
// and an uncommitted PROOF frame, a VERIFY frame and a value-carrying SENDER frame. Its hash and
// gas come from an independent implementation of the EIP-8141 and EIP-8250 pseudocode.
const keyedProofFrameTx = "0x06f901c88501a5cdc305c2050903941111111111111111111111111111111111111111f90197f8c30408942222222222222222222222222222222222222222c4821f408080b8a4000000000000000000000000abababababababababababababababababababab5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c00000000000000000000000000000000000000000000000000000000000000000000000000000000f8870480942222222222222222222222222222222222222222c48223288080b868000000000000000000000000abababababababababababababababababababab000000000000000000000000000000000000000000000000000000000000000000070007000700070007000700070007000700070007000700070007000700070007000700070007ce010380c4824e2080808400010203f8380280943333333333333333333333333333333333333333c6827530821388880de0b6b3a76400009000000000000000000000ffffffffffffcd87038d7ea4c680008477359400c0"

func TestIdentifyingHashMatchesEIPVectors(t *testing.T) {
	data, err := os.ReadFile("testdata/eip8141-transaction-hash-vectors.json")
	require.NoError(t, err)

	var vectors []struct {
		Name           string `json:"name"`
		RawTransaction string `json:"rawTransaction"`
		TxHash         string `json:"txHash"`
	}
	require.NoError(t, json.Unmarshal(data, &vectors))
	require.NotEmpty(t, vectors)

	for _, vector := range vectors {
		t.Run(vector.Name, func(t *testing.T) {
			hash, err := identifyingHash(hexutil.MustDecode(vector.RawTransaction)[1:])
			require.NoError(t, err)
			assert.Equal(t, vector.TxHash, hash.Hex())
		})
	}
}

func TestDecodeProofFrameTransaction(t *testing.T) {
	tx, err := Decode(hexutil.MustDecode(keyedProofFrameTx))
	require.NoError(t, err)

	assert.Equal(t, "0x8830728cab6e34b7b41e91a9514e9d69f2d5dad31c4fe327d11c2c475393bb41", tx.Hash.Hex())
	assert.Equal(t, common.HexToAddress("0x1111111111111111111111111111111111111111"), tx.Sender)
	assert.Equal(t, uint64(3), tx.NonceSeq)
	assert.Len(t, tx.NonceKeys, 2)
	assert.Len(t, tx.Frames, 4)
	assert.Empty(t, tx.Signatures)
	assert.Equal(t, uint64(460), tx.Size)

	gas, err := tx.MaxGas()
	require.NoError(t, err)
	assert.Equal(t, uint64(119968), gas)

	price, err := tx.GasPrice(big.NewInt(7))
	require.NoError(t, err)
	assert.Equal(t, "2000000007", price.String())
}

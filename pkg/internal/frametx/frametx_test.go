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
const keyedProofFrameTx = "0x06f901c88501a5cdc305c2050903941111111111111111111111111111111111111111f90197f8c30308942222222222222222222222222222222222222222c4821f408080b8a4000000000000000000000000abababababababababababababababababababab5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c00000000000000000000000000000000000000000000000000000000000000000000000000000000f8870380942222222222222222222222222222222222222222c48223288080b868000000000000000000000000abababababababababababababababababababab000000000000000000000000000000000000000000000000000000000000000000070007000700070007000700070007000700070007000700070007000700070007000700070007ce010380c4824e2080808400010203f8380280943333333333333333333333333333333333333333c6827530821388880de0b6b3a76400009000000000000000000000ffffffffffffcd87038d7ea4c680008477359400c0"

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

	assert.Equal(t, "0x072fe2602bf07c36ee2d59b8b7db59c8724ca1ce8705f82b17cf871a7a69b700", tx.Hash.Hex())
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

// In the signature-list encoding mode 3 is EIP-7906's ASSERT, so its data is priced as ordinary
// data, the same as a DEFAULT frame carrying the same bytes.
func TestSignatureListAssertFrameIsNotPricedAsProof(t *testing.T) {
	assertTx, err := Decode(hexutil.MustDecode("0x06f9014801c007941111111111111111111111111111111111111111f8a0f87f0380943333333333333333333333333333333333333333c48275308080b8605a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0000000000000000000000000000000000000000000000000000000000000000de0280943333333333333333333333333333333333333333c4827530808080f87cf87a01941111111111111111111111111111111111111111a02222222222222222222222222222222222222222222222222222222222222222b8414444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444ce880de0b6b3a7640000843b9aca00c0"))
	require.NoError(t, err)

	defaultTx, err := Decode(hexutil.MustDecode("0x06f9014801c007941111111111111111111111111111111111111111f8a0f87f8080943333333333333333333333333333333333333333c48275308080b8605a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0000000000000000000000000000000000000000000000000000000000000000de0280943333333333333333333333333333333333333333c4827530808080f87cf87a01941111111111111111111111111111111111111111a02222222222222222222222222222222222222222222222222222222222222222b8414444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444ce880de0b6b3a7640000843b9aca00c0"))
	require.NoError(t, err)

	assertGas, err := assertTx.MaxGas()
	require.NoError(t, err)

	defaultGas, err := defaultTx.MaxGas()
	require.NoError(t, err)

	assert.Equal(t, defaultGas, assertGas)
}

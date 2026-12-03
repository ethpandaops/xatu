package ethereum

import (
	"testing"

	"github.com/ethereum/go-ethereum/crypto/kzg4844"
	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func testBlob(t *testing.T, seed byte) (*deneb.Blob, deneb.KZGCommitment) {
	t.Helper()

	var blob deneb.Blob
	for i := 0; i < len(blob); i += 32 {
		blob[i+31] = seed + byte(i/32)
	}

	commitment, err := kzg4844.BlobToCommitment((*kzg4844.Blob)(&blob))
	require.NoError(t, err)

	return &blob, deneb.KZGCommitment(commitment)
}

func TestBlobsByCommitment(t *testing.T) {
	a, commitA := testBlob(t, 1)
	b, commitB := testBlob(t, 2)
	c, commitC := testBlob(t, 3)

	t.Run("one blob per commitment keeps the beacon node's order", func(t *testing.T) {
		got, err := blobsByCommitment([]deneb.KZGCommitment{commitA, commitB}, []*deneb.Blob{a, b})
		require.NoError(t, err)
		assert.Equal(t, []*deneb.Blob{a, b}, got)
	})

	t.Run("a blob committed twice and returned once fills both indices", func(t *testing.T) {
		got, err := blobsByCommitment(
			[]deneb.KZGCommitment{commitA, commitB, commitA, commitC},
			[]*deneb.Blob{c, a, b},
		)
		require.NoError(t, err)
		assert.Equal(t, []*deneb.Blob{a, b, a, c}, got)
	})

	t.Run("a missing blob is an error", func(t *testing.T) {
		_, err := blobsByCommitment([]deneb.KZGCommitment{commitA, commitB, commitA}, []*deneb.Blob{a})
		require.ErrorContains(t, err, "1 blobs for 3 commitments, none for commitment 1")
	})

	t.Run("no response is an error", func(t *testing.T) {
		_, err := blobsByCommitment([]deneb.KZGCommitment{commitA}, nil)
		require.Error(t, err)
	})
}

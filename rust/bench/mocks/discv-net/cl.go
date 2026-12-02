package main

import (
	"bufio"
	"crypto/ecdsa"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"sync/atomic"
	"time"

	gcrypto "github.com/ethereum/go-ethereum/crypto"
	"github.com/golang/snappy"
	"github.com/libp2p/go-libp2p"
	"github.com/libp2p/go-libp2p/core/crypto"
	"github.com/libp2p/go-libp2p/core/network"
	"github.com/libp2p/go-libp2p/core/protocol"
	"github.com/libp2p/go-libp2p/p2p/security/noise"
	"github.com/libp2p/go-libp2p/p2p/transport/tcp"
)

var libp2pStatuses atomic.Int64

const reqPrefix = "/eth2/beacon_chain/req/"

func readRequest(s network.Stream, size int) ([]byte, error) {
	r := bufio.NewReader(s)

	n, err := binary.ReadUvarint(r)
	if err != nil {
		return nil, err
	}

	if int(n) != size {
		return nil, fmt.Errorf("unexpected request size %d", n)
	}

	buf := make([]byte, n)
	if _, err := io.ReadFull(snappy.NewReader(r), buf); err != nil {
		return nil, err
	}

	return buf, nil
}

func writeResponse(s network.Stream, payload []byte) error {
	header := []byte{0}
	header = binary.AppendUvarint(header, uint64(len(payload)))

	if _, err := s.Write(header); err != nil {
		return err
	}

	w := snappy.NewBufferedWriter(s)
	if _, err := w.Write(payload); err != nil {
		return err
	}

	return w.Close()
}

func (c *chain) statusSSZ(v2 bool) []byte {
	out := make([]byte, 0, 92)
	out = append(out, c.forkDigest[:]...)
	fr := c.finalizedRoot()
	out = append(out, fr[:]...)
	out = binary.LittleEndian.AppendUint64(out, c.finalizedEpoch())
	hr := c.headRoot()
	out = append(out, hr[:]...)
	out = binary.LittleEndian.AppendUint64(out, c.headSlot())

	if v2 {
		out = binary.LittleEndian.AppendUint64(out, 0)
	}

	return out
}

func metadataSSZ(v3 bool) []byte {
	out := binary.LittleEndian.AppendUint64(nil, 1)
	out = append(out, 0xff, 0, 0, 0, 0, 0, 0, 0)
	out = append(out, 0x0f)

	if v3 {
		out = binary.LittleEndian.AppendUint64(out, 4)
	}

	return out
}

func startLibp2p(key *ecdsa.PrivateKey, ip net.IP, port, idx int, c *chain) (func(), error) {
	priv, err := crypto.UnmarshalSecp256k1PrivateKey(gcrypto.FromECDSA(key))
	if err != nil {
		return nil, err
	}

	h, err := libp2p.New(
		libp2p.ListenAddrStrings(fmt.Sprintf("/ip4/%s/tcp/%d", ip, port)),
		libp2p.Identity(priv),
		libp2p.UserAgent(fmt.Sprintf("Lighthouse/v8.0.0-mock-%d/x86_64-linux", idx)),
		libp2p.Transport(tcp.NewTCPTransport),
		libp2p.Security(noise.ID, noise.New),
		libp2p.DefaultMuxers,
		libp2p.DisableRelay(),
		libp2p.ResourceManager(&network.NullResourceManager{}),
	)
	if err != nil {
		return nil, err
	}

	handle := func(proto string, reqSize int, respond func() []byte) {
		h.SetStreamHandler(protocol.ID(reqPrefix+proto), func(s network.Stream) {
			defer s.Close()

			_ = s.SetDeadline(time.Now().Add(10 * time.Second))

			if reqSize > 0 {
				if _, err := readRequest(s, reqSize); err != nil {
					_ = s.Reset()

					return
				}
			}

			if respond == nil {
				return
			}

			if err := writeResponse(s, respond()); err != nil {
				_ = s.Reset()

				return
			}

			if proto == "status/1/ssz_snappy" || proto == "status/2/ssz_snappy" {
				libp2pStatuses.Add(1)
			}
		})
	}

	handle("status/1/ssz_snappy", 84, func() []byte { return c.statusSSZ(false) })
	handle("status/2/ssz_snappy", 92, func() []byte { return c.statusSSZ(true) })
	handle("metadata/2/ssz_snappy", 0, func() []byte { return metadataSSZ(false) })
	handle("metadata/3/ssz_snappy", 0, func() []byte { return metadataSSZ(true) })
	handle("ping/1/ssz_snappy", 8, func() []byte { return binary.LittleEndian.AppendUint64(nil, 1) })
	handle("goodbye/1/ssz_snappy", 8, nil)

	return func() { _ = h.Close() }, nil
}

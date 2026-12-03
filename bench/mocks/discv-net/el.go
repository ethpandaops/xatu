package main

import (
	"crypto/ecdsa"
	"errors"
	"fmt"
	"math/big"
	"net"
	"sync/atomic"
	"time"

	"github.com/ethereum/go-ethereum/common"
	gcrypto "github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p"
	"github.com/ethereum/go-ethereum/p2p/rlpx"
	"github.com/ethereum/go-ethereum/rlp"
)

var rlpxStatuses atomic.Int64

const (
	helloCode  = 0x00
	discCode   = 0x01
	pingCode   = 0x02
	pongCode   = 0x03
	statusCode = 0x10
)

type hello struct {
	Version    uint64
	Name       string
	Caps       []p2p.Cap
	ListenPort uint64
	ID         []byte
	Rest       []rlp.RawValue `rlp:"tail"`
}

type status68 struct {
	ProtocolVersion uint32
	NetworkID       uint64
	TD              *big.Int
	Head            common.Hash
	Genesis         common.Hash
	ForkID          forkID
}

type status69 struct {
	ProtocolVersion uint32
	NetworkID       uint64
	Genesis         common.Hash
	ForkID          forkID
	EarliestBlock   uint64
	LatestBlock     uint64
	LatestBlockHash common.Hash
}

// Avoids go-ethereum's p2p.Server, whose per-server node database costs 4 MB.
func startRLPx(key *ecdsa.PrivateKey, ip net.IP, port, idx int, c *chain) (func(), error) {
	ln, err := net.Listen("tcp4", fmt.Sprintf("%s:%d", ip, port))
	if err != nil {
		return nil, err
	}

	versions := []uint{68}
	if idx%2 == 0 {
		versions = []uint{69, 68}
	}

	name := fmt.Sprintf("Geth/v1.17.6-mock-%d/linux-amd64/go1.25", idx)

	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}

			go serveRLPx(conn, key, name, versions, c)
		}
	}()

	return func() { _ = ln.Close() }, nil
}

func serveRLPx(fd net.Conn, key *ecdsa.PrivateKey, name string, versions []uint, c *chain) {
	defer fd.Close()

	conn := rlpx.NewConn(fd, nil)
	_ = conn.SetDeadline(time.Now().Add(10 * time.Second))

	if _, err := conn.Handshake(key); err != nil {
		return
	}

	caps := make([]p2p.Cap, 0, len(versions))
	for _, v := range versions {
		caps = append(caps, p2p.Cap{Name: "eth", Version: v})
	}

	ours, _ := rlp.EncodeToBytes(&hello{Version: 5, Name: name, Caps: caps, ID: gcrypto.FromECDSAPub(&key.PublicKey)[1:]})
	if _, err := conn.Write(helloCode, ours); err != nil {
		return
	}

	code, data, _, err := conn.Read()
	if err != nil || code != helloCode {
		return
	}

	var theirs hello
	if err := rlp.DecodeBytes(data, &theirs); err != nil {
		return
	}

	version, err := sharedVersion(versions, theirs.Caps)
	if err != nil {
		disc, _ := rlp.EncodeToBytes([]uint{uint(p2p.DiscUselessPeer)})
		_, _ = conn.Write(discCode, disc)

		return
	}

	conn.SetSnappy(true)

	var packet any
	if version == 68 {
		packet = &status68{ProtocolVersion: 68, NetworkID: c.elNetworkID, TD: big.NewInt(0), Head: c.elHead, Genesis: c.elGenesis, ForkID: c.elForkID}
	} else {
		packet = &status69{ProtocolVersion: uint32(version), NetworkID: c.elNetworkID, Genesis: c.elGenesis, ForkID: c.elForkID, LatestBlock: c.elHeadNumber, LatestBlockHash: c.elHead}
	}

	payload, _ := rlp.EncodeToBytes(packet)
	if _, err := conn.Write(statusCode, payload); err != nil {
		return
	}

	rlpxStatuses.Add(1)

	for {
		code, _, _, err := conn.Read()
		if err != nil {
			return
		}

		if code == pingCode {
			_, _ = conn.Write(pongCode, []byte{0xc0})
		}
	}
}

func sharedVersion(ours []uint, theirs []p2p.Cap) (uint, error) {
	for _, v := range ours {
		for _, t := range theirs {
			if t.Name == "eth" && t.Version == v {
				return v, nil
			}
		}
	}

	return 0, errors.New("no shared eth version")
}

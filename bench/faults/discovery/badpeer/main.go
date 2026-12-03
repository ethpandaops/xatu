// Command badpeer is a discv4 node that answers every FindNode with two neighbours: a valid node and a node whose
// 64-byte public key is not a point on secp256k1. It writes its own enode URL, then the valid and the invalid
// neighbour's enode URLs, one per line, to -out.
package main

import (
	"crypto/ecdsa"
	"encoding/hex"
	"flag"
	"fmt"
	"log"
	"math/big"
	"net"
	"os"
	"time"

	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/discover/v4wire"
	"github.com/ethereum/go-ethereum/p2p/enode"
)

func neighbour(ip net.IP, key v4wire.Pubkey) v4wire.Node {
	return v4wire.Node{IP: ip, UDP: 30303, TCP: 30303, ID: key}
}

func enodeURL(n v4wire.Node) string {
	return fmt.Sprintf("enode://%s@%s:%d", hex.EncodeToString(n.ID[:]), n.IP, n.TCP)
}

func main() {
	addr := flag.String("addr", "127.0.0.1:27360", "UDP listen address")
	out := flag.String("out", "badpeer.records", "file to write the boot enode, valid and invalid neighbour to")
	flag.Parse()

	self, err := crypto.GenerateKey()
	if err != nil {
		log.Fatal(err)
	}

	validKey, err := crypto.GenerateKey()
	if err != nil {
		log.Fatal(err)
	}

	invalidKey := v4wire.EncodePubkey(&validKey.PublicKey)
	y := new(big.Int).Add(new(big.Int).SetBytes(invalidKey[32:]), big.NewInt(1))
	y.FillBytes(invalidKey[32:])

	valid := neighbour(net.IPv4(240, 0, 0, 7).To4(), v4wire.EncodePubkey(&validKey.PublicKey))
	invalid := neighbour(net.IPv4(240, 0, 0, 8).To4(), invalidKey)

	udpAddr, err := net.ResolveUDPAddr("udp4", *addr)
	if err != nil {
		log.Fatal(err)
	}

	conn, err := net.ListenUDP("udp4", udpAddr)
	if err != nil {
		log.Fatal(err)
	}

	boot := enode.NewV4(&self.PublicKey, udpAddr.IP, udpAddr.Port, udpAddr.Port).URLv4()
	if err := os.WriteFile(*out, []byte(boot+"\n"+enodeURL(valid)+"\n"+enodeURL(invalid)+"\n"), 0o644); err != nil {
		log.Fatal(err)
	}

	log.Printf("listening on %s as %s", *addr, boot)
	serve(conn, self, []v4wire.Node{valid, invalid})
}

func serve(conn *net.UDPConn, key *ecdsa.PrivateKey, nodes []v4wire.Node) {
	buf := make([]byte, 1280)

	for {
		n, from, err := conn.ReadFromUDP(buf)
		if err != nil {
			log.Fatal(err)
		}

		packet, _, hash, err := v4wire.Decode(buf[:n])
		if err != nil {
			continue
		}

		log.Printf("%s from %s", packet.Name(), from)

		expiration := uint64(time.Now().Add(20 * time.Second).Unix())

		var reply v4wire.Packet

		switch packet.(type) {
		case *v4wire.Ping:
			reply = &v4wire.Pong{
				To:         v4wire.NewEndpoint(from.AddrPort(), 0),
				ReplyTok:   hash,
				Expiration: expiration,
			}
		case *v4wire.Findnode:
			reply = &v4wire.Neighbors{Nodes: nodes, Expiration: expiration}
		default:
			continue
		}

		data, _, err := v4wire.Encode(key, reply)
		if err != nil {
			log.Fatal(err)
		}

		if _, err := conn.WriteToUDP(data, from); err != nil {
			log.Printf("write to %s: %v", from, err)
		}

		if _, ok := packet.(*v4wire.Ping); ok {
			ping, _, err := v4wire.Encode(key, &v4wire.Ping{
				Version:    4,
				To:         v4wire.NewEndpoint(from.AddrPort(), 0),
				Expiration: expiration,
			})
			if err == nil {
				_, _ = conn.WriteToUDP(ping, from)
			}
		}
	}
}

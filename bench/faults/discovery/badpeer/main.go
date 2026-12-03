// Command badpeer is a discv4 node that answers every FindNode with one neighbour per relay case: a public node, nodes
// on loopback, private, link-local, special-purpose, multicast and unspecified addresses, a node with a UDP port of
// 1024 or less, one without a TCP port, and one whose public key is not on secp256k1. Whether a crawler accepts the
// local addresses depends on how local this node's -addr is. It writes one line per case to -out: the case name, the
// node id (empty for the invalid key) and the enode URL, tab separated, starting with itself as "boot".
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
	"strings"
	"time"

	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/discover/v4wire"
	"github.com/ethereum/go-ethereum/p2p/enode"
)

type relayCase struct {
	name     string
	ip       net.IP
	udp, tcp uint16
	offCurve bool
}

var cases = []relayCase{
	{name: "public", ip: net.IPv4(240, 0, 0, 7), udp: 30303, tcp: 30303},
	{name: "loopback", ip: net.IPv4(127, 0, 0, 2), udp: 30303, tcp: 30303},
	{name: "private", ip: net.IPv4(10, 1, 2, 3), udp: 30303, tcp: 30303},
	{name: "link-local", ip: net.IPv4(169, 254, 1, 2), udp: 30303, tcp: 30303},
	{name: "special", ip: net.IPv4(198, 51, 100, 7), udp: 30303, tcp: 30303},
	{name: "multicast", ip: net.IPv4(224, 0, 0, 7), udp: 30303, tcp: 30303},
	{name: "unspecified", ip: net.IPv4(0, 0, 0, 0), udp: 30303, tcp: 30303},
	{name: "low-udp-port", ip: net.IPv4(240, 0, 0, 9), udp: 1000, tcp: 30303},
	{name: "no-tcp-port", ip: net.IPv4(240, 0, 0, 10), udp: 30303, tcp: 0},
	{name: "off-curve-key", ip: net.IPv4(240, 0, 0, 8), udp: 30303, tcp: 30303, offCurve: true},
}

func main() {
	addr := flag.String("addr", "127.0.0.1:27360", "UDP listen address")
	out := flag.String("out", "badpeer.records", "file to write the cases to")
	flag.Parse()

	self, err := crypto.GenerateKey()
	if err != nil {
		log.Fatal(err)
	}

	udpAddr, err := net.ResolveUDPAddr("udp4", *addr)
	if err != nil {
		log.Fatal(err)
	}

	conn, err := net.ListenUDP("udp4", udpAddr)
	if err != nil {
		log.Fatal(err)
	}

	boot := enode.NewV4(&self.PublicKey, udpAddr.IP, udpAddr.Port, udpAddr.Port)
	lines := []string{fmt.Sprintf("boot\t%s\t%s", boot.ID(), boot.URLv4())}
	nodes := make([]v4wire.Node, 0, len(cases))

	for _, c := range cases {
		key, err := crypto.GenerateKey()
		if err != nil {
			log.Fatal(err)
		}

		id := enode.PubkeyToIDV4(&key.PublicKey).String()
		pub := v4wire.EncodePubkey(&key.PublicKey)

		if c.offCurve {
			y := new(big.Int).Add(new(big.Int).SetBytes(pub[32:]), big.NewInt(1))
			y.FillBytes(pub[32:])
			id = ""
		}

		n := v4wire.Node{IP: c.ip.To4(), UDP: c.udp, TCP: c.tcp, ID: pub}
		nodes = append(nodes, n)
		lines = append(lines, fmt.Sprintf("%s\t%s\tenode://%s@%s:%d", c.name, id, hex.EncodeToString(pub[:]), n.IP, n.TCP))
	}

	if err := os.WriteFile(*out, []byte(strings.Join(lines, "\n")+"\n"), 0o644); err != nil {
		log.Fatal(err)
	}

	log.Printf("listening on %s as %s", *addr, boot.URLv4())
	serve(conn, self, nodes)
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

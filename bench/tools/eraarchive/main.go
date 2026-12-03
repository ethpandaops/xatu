// Command eraarchive writes era files (and Gloas envelope sidecars) for a beacon node's blocks and
// serves them over HTTP with Range support, as the cannon's ethereum.blockArchive reads them.
package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strconv"

	"github.com/golang/snappy"
)

const (
	typeVersion     = 0x3265
	typeBlock       = 0x0001
	typeState       = 0x0002
	typeSlotIndex   = 0x3269
	typeEnvelope    = 0x0180
	entryHeaderSize = 8
)

func entry(typ uint16, data []byte) []byte {
	out := make([]byte, entryHeaderSize, entryHeaderSize+len(data))
	binary.LittleEndian.PutUint16(out[0:2], typ)
	binary.LittleEndian.PutUint32(out[2:6], uint32(len(data)))

	return append(out, data...)
}

func slotIndex(start uint64, offsets []int64) []byte {
	data := binary.LittleEndian.AppendUint64(nil, start)
	for _, o := range offsets {
		data = binary.LittleEndian.AppendUint64(data, uint64(o))
	}

	return entry(typeSlotIndex, binary.LittleEndian.AppendUint64(data, uint64(len(offsets))))
}

func framed(data []byte) []byte {
	var buf bytes.Buffer

	w := snappy.NewBufferedWriter(&buf)
	if _, err := w.Write(data); err != nil {
		log.Fatal(err)
	}

	if err := w.Close(); err != nil {
		log.Fatal(err)
	}

	return buf.Bytes()
}

// get returns the SSZ body and consensus version of a beacon API object; nil for a 404.
func get(url string) ([]byte, string) {
	req, err := http.NewRequest(http.MethodGet, url, http.NoBody)
	if err != nil {
		log.Fatal(err)
	}

	req.Header.Set("Accept", "application/octet-stream")

	rsp, err := http.DefaultClient.Do(req)
	if err != nil {
		log.Fatal(err)
	}
	defer rsp.Body.Close()

	body, err := io.ReadAll(rsp.Body)
	if err != nil {
		log.Fatal(err)
	}

	switch rsp.StatusCode {
	case http.StatusOK:
		return body, rsp.Header.Get("Eth-Consensus-Version")
	case http.StatusNotFound:
		return nil, ""
	default:
		log.Fatalf("%s: status %d: %s", url, rsp.StatusCode, body)
	}

	return nil, ""
}

// e2s lays out one era's entries by slot, then the slot index and, for an era file, a state entry
// and its index.
func e2s(start, slotsPerEra uint64, typ uint16, entries map[uint64][]byte, eraFile bool) []byte {
	file := entry(typeVersion, nil)
	positions := map[uint64]int64{}

	for slot := start; slot < start+slotsPerEra; slot++ {
		if data, ok := entries[slot]; ok {
			positions[slot] = int64(len(file))
			file = append(file, entry(typ, framed(data))...)
		}
	}

	statePos := int64(len(file))
	if eraFile {
		file = append(file, entry(typeState, framed([]byte("state")))...)
	}

	indexPos := int64(len(file))
	offsets := make([]int64, slotsPerEra)

	for i := range offsets {
		if pos, ok := positions[start+uint64(i)]; ok {
			offsets[i] = pos - indexPos
		}
	}

	file = append(file, slotIndex(start, offsets)...)
	if eraFile {
		stateIndexPos := int64(len(file))
		file = append(file, slotIndex(start+slotsPerEra, []int64{statePos - stateIndexPos})...)
	}

	return file
}

func main() {
	beacon := flag.String("beacon", "http://127.0.0.1:5052", "beacon node to read blocks from")
	network := flag.String("network", "", "era file name prefix")
	toSlot := flag.Uint64("to-slot", 0, "last slot to archive; later slots of its era are archived as missed")
	dir := flag.String("dir", "", "directory to write the era files to")
	serve := flag.String("serve", "", "serve the directory on this address once written")
	flag.Parse()

	var spec struct {
		Data map[string]any `json:"data"`
	}

	rsp, err := http.Get(*beacon + "/eth/v1/config/spec")
	if err != nil {
		log.Fatal(err)
	}

	if err := json.NewDecoder(rsp.Body).Decode(&spec); err != nil {
		log.Fatal(err)
	}

	rsp.Body.Close()

	slotsPerEra, err := strconv.ParseUint(fmt.Sprint(spec.Data["SLOTS_PER_HISTORICAL_ROOT"]), 10, 64)
	if err != nil {
		log.Fatal(err)
	}

	if err := os.MkdirAll(*dir, 0o755); err != nil {
		log.Fatal(err)
	}

	for era := uint64(1); (era-1)*slotsPerEra <= *toSlot; era++ {
		start := (era - 1) * slotsPerEra
		blocks, envelopes := map[uint64][]byte{}, map[uint64][]byte{}

		for slot := start; slot < start+slotsPerEra && slot <= *toSlot; slot++ {
			block, version := get(fmt.Sprintf("%s/eth/v2/beacon/blocks/%d", *beacon, slot))
			if block == nil {
				continue
			}

			blocks[slot] = block

			if version == "gloas" || version == "heze" {
				if envelope, _ := get(fmt.Sprintf("%s/eth/v1/beacon/execution_payload_envelopes/%d", *beacon, slot)); envelope != nil {
					envelopes[slot] = envelope
				}
			}
		}

		base := fmt.Sprintf("%s-%05d-%s", *network, era, hex.EncodeToString(binary.BigEndian.AppendUint32(nil, uint32(len(blocks)))))
		if err := os.WriteFile(filepath.Join(*dir, base+".era"), e2s(start, slotsPerEra, typeBlock, blocks, true), 0o644); err != nil {
			log.Fatal(err)
		}

		if len(envelopes) > 0 {
			if err := os.WriteFile(filepath.Join(*dir, base+".envelopes.e2s"), e2s(start, slotsPerEra, typeEnvelope, envelopes, false), 0o644); err != nil {
				log.Fatal(err)
			}
		}

		log.Printf("era %d: %d blocks, %d envelopes", era, len(blocks), len(envelopes))
	}

	if *serve != "" {
		log.Printf("serving %s on %s", *dir, *serve)
		log.Fatal(http.ListenAndServe(*serve, http.FileServer(http.Dir(*dir))))
	}
}

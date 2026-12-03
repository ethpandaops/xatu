// Command capsink is an HTTP output sink that records one line per received event: its name, epoch, slot and a hash of
// its content without the fields that differ between runs (event id and time, client id, version and clock drift).
// A validators event is recorded as one line per validator, since its chunks are not ordered.
//
// POST /__mode?m=ok|fail|delay|hang&ms=N switches how event posts are answered: ok records and answers 200, fail
// answers 503 without recording, delay waits N ms and then records, hang waits N ms and answers 503 without
// recording. GET /__mode returns the counts of recorded and rejected posts.
package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"compress/zlib"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"
)

type sink struct {
	mu       sync.Mutex
	out      *bufio.Writer
	file     *os.File
	mode     string
	delay    time.Duration
	posts    int
	rejected int
	events   int
}

func main() {
	addr := flag.String("addr", "127.0.0.1:19245", "listen address")
	path := flag.String("out", "events.txt", "file the event lines are appended to")
	flag.Parse()

	f, err := os.OpenFile(*path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		log.Fatal(err)
	}

	s := &sink{out: bufio.NewWriter(f), file: f, mode: "ok"}

	http.HandleFunc("/__mode", s.control)
	http.HandleFunc("/", s.receive)
	log.Fatal(http.ListenAndServe(*addr, nil))
}

func (s *sink) control(w http.ResponseWriter, r *http.Request) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if r.Method == http.MethodPost {
		s.mode = r.URL.Query().Get("m")
		ms, _ := strconv.Atoi(r.URL.Query().Get("ms"))
		s.delay = time.Duration(ms) * time.Millisecond
	}

	_ = json.NewEncoder(w).Encode(map[string]any{"mode": s.mode, "posts": s.posts, "rejected": s.rejected, "events": s.events})
}

func (s *sink) receive(w http.ResponseWriter, r *http.Request) {
	body, err := readBody(r)
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	s.mu.Lock()
	mode, delay := s.mode, s.delay
	s.mu.Unlock()

	if mode == "delay" || mode == "hang" {
		time.Sleep(delay)
	}

	if mode == "fail" || mode == "hang" {
		s.mu.Lock()
		s.rejected++
		s.mu.Unlock()
		http.Error(w, "injected fault", http.StatusServiceUnavailable)

		return
	}

	var lines []string

	for _, raw := range bytes.Split(body, []byte("\n")) {
		if len(bytes.TrimSpace(raw)) == 0 {
			continue
		}

		line, err := key(raw)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		lines = append(lines, line)
	}

	s.mu.Lock()
	for _, l := range lines {
		_, _ = s.out.WriteString(l)
	}

	err = s.out.Flush()
	s.posts++
	s.events += len(lines)
	s.mu.Unlock()

	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	w.WriteHeader(http.StatusOK)
}

func readBody(r *http.Request) ([]byte, error) {
	var reader io.Reader = r.Body

	switch r.Header.Get("Content-Encoding") {
	case "gzip":
		gz, err := gzip.NewReader(r.Body)
		if err != nil {
			return nil, err
		}

		reader = gz
	case "deflate", "zlib":
		z, err := zlib.NewReader(r.Body)
		if err != nil {
			return nil, err
		}

		reader = z
	}

	return io.ReadAll(reader)
}

func key(raw []byte) (string, error) {
	var e map[string]any
	if err := json.Unmarshal(raw, &e); err != nil {
		return "", err
	}

	ev, _ := e["event"].(map[string]any)
	name, _ := ev["name"].(string)

	delete(ev, "id")
	delete(ev, "date_time")

	meta, _ := e["meta"].(map[string]any)
	client, _ := meta["client"].(map[string]any)

	for _, k := range []string{"id", "version", "clock_drift", "implementation"} {
		delete(client, k)
	}

	epoch, slot := find(client[name], "epoch"), find(client[name], "slot")

	if name == validatorsEvent {
		data, _ := e[name].(map[string]any)
		validators, _ := data["validators"].([]any)

		var lines strings.Builder

		for _, v := range validators {
			h, err := hash(map[string]any{"epoch": epoch, "validator": v})
			if err != nil {
				return "", err
			}

			fmt.Fprintf(&lines, "%s %s %s %s\n", name, epoch, slot, h)
		}

		return lines.String(), nil
	}

	if strings.HasPrefix(name, executionPrefix) {
		return executionRows(name, e[name])
	}

	h, err := hash(e)
	if err != nil {
		return "", err
	}

	return fmt.Sprintf("%s %s %s %s\n", name, epoch, slot, h), nil
}

const executionPrefix = "EXECUTION_CANONICAL_"

func executionRows(name string, data any) (string, error) {
	fields, _ := data.(map[string]any)

	var lines strings.Builder

	for _, list := range fields {
		rows, _ := list.([]any)

		for _, row := range rows {
			h, err := hash(row)
			if err != nil {
				return "", err
			}

			block := "-"
			if r, ok := row.(map[string]any); ok {
				block = fmt.Sprint(r["block_number"])
			}

			fmt.Fprintf(&lines, "%s - %s %s\n", name, block, h)
		}
	}

	return lines.String(), nil
}

const validatorsEvent = "BEACON_API_ETH_V1_BEACON_VALIDATORS"

func hash(v any) (string, error) {
	canonical, err := json.Marshal(v)
	if err != nil {
		return "", err
	}

	sum := sha256.Sum256(canonical)

	return hex.EncodeToString(sum[:12]), nil
}

func find(v any, field string) string {
	m, ok := v.(map[string]any)
	if !ok {
		return "-"
	}

	if f, ok := m[field].(map[string]any); ok {
		if n, ok := f["number"].(string); ok {
			return n
		}
	}

	for _, k := range []string{"block", "epoch", "slot"} {
		if r := find(m[k], field); r != "-" {
			return r
		}
	}

	return "-"
}

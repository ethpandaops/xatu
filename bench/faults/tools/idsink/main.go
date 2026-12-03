// Command idsink is an HTTP sink for the http output that identifies every event, so fault scenarios count
// loss and duplication exactly, and that can be switched into failure modes at runtime.
//
// With -identity data (the default) an event's identity is its name plus every top-level field except "event"
// and "meta", so two deliveries of the same upstream message share an identity while client metadata is ignored.
// With -identity scrubbed it is the whole event minus the fields that differ between two deliveries of the same
// message (event id and date_time, client id and clock drift, and timing fields such as slot_start_diff), for
// events whose identifying fields live in meta, such as attestations with their attesting validator.
//
// The data listener (-addr) accepts POSTed newline-delimited JSON. The control listener (-control) serves:
//
//	GET  /stats  event, unique and duplicate counts, in total and per event name
//	GET  /keys   one "name<TAB>key<TAB>count" line per identity
//	POST /reset  clears every count
//	POST /mode   {"mode": "ok"|"error"|"hang"|"down", "status": 503, "delay_ms": 0}
//
// "error" answers every request with status without counting it, "hang" never answers, "down" closes the data
// listener and its connections so clients get connection refused, and delay_ms delays every answer. A request
// whose client gave up before the answer is not counted.
package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"compress/zlib"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"sort"
	"sync"
	"time"

	"github.com/golang/snappy"
	"github.com/klauspost/compress/zstd"
)

type key [16]byte

type mode struct {
	Mode    string `json:"mode"`
	Status  int    `json:"status"`
	DelayMS int    `json:"delay_ms"`
}

type counts struct {
	Events int64 `json:"events"`
	Unique int64 `json:"unique"`
}

type sink struct {
	identity func([]byte) (string, key, error)

	mu       sync.Mutex
	seen     map[key]uint32
	names    map[key]string
	byName   map[string]*counts
	events   int64
	requests int64
	rejected int64
	aborted  int64
	first    time.Time
	last     time.Time

	modeMu  sync.RWMutex
	mode    mode
	release chan struct{}

	addr   string
	srvMu  sync.Mutex
	server *http.Server
}

func newSink(addr string) *sink {
	return &sink{
		seen:    map[key]uint32{},
		names:   map[key]string{},
		byName:  map[string]*counts{},
		mode:    mode{Mode: "ok"},
		release: make(chan struct{}),
		addr:    addr,
	}
}

var volatile = map[string]bool{
	"slot_start_diff":                 true,
	"requested_at_slot_start_diff_ms": true,
	"request_duration_ms":             true,
	"timestamp":                       true,
	"clock_drift":                     true,
}

func scrub(v any) any {
	switch t := v.(type) {
	case map[string]any:
		for k, child := range t {
			if volatile[k] {
				delete(t, k)

				continue
			}

			t[k] = scrub(child)
		}
	case []any:
		for i, child := range t {
			t[i] = scrub(child)
		}
	}

	return v
}

func scrubbedIdentity(line []byte) (string, key, error) {
	var ev map[string]any
	if err := json.Unmarshal(line, &ev); err != nil {
		return "", key{}, err
	}

	header, _ := ev["event"].(map[string]any)
	name, _ := header["name"].(string)
	ev["event"] = name

	if meta, ok := ev["meta"].(map[string]any); ok {
		if client, ok := meta["client"].(map[string]any); ok {
			delete(client, "id")
		}
	}

	canonical, err := json.Marshal(scrub(ev))
	if err != nil {
		return "", key{}, err
	}

	sum := sha256.Sum256(canonical)

	var out key

	copy(out[:], sum[:])

	return name, out, nil
}

func dataIdentity(line []byte) (string, key, error) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(line, &fields); err != nil {
		return "", key{}, err
	}

	var ev struct {
		Name string `json:"name"`
	}
	if err := json.Unmarshal(fields["event"], &ev); err != nil {
		return "", key{}, err
	}

	names := make([]string, 0, len(fields))
	for k := range fields {
		if k != "event" && k != "meta" {
			names = append(names, k)
		}
	}

	sort.Strings(names)

	h := sha256.New()
	h.Write([]byte(ev.Name))

	for _, k := range names {
		h.Write([]byte{0})
		h.Write([]byte(k))
		h.Write([]byte{0})
		h.Write(fields[k])
	}

	var out key

	copy(out[:], h.Sum(nil))

	return ev.Name, out, nil
}

func decode(r *http.Request) (io.Reader, error) {
	switch r.Header.Get("Content-Encoding") {
	case "gzip":
		return gzip.NewReader(r.Body)
	case "deflate":
		return zlib.NewReader(r.Body)
	case "zstd":
		d, err := zstd.NewReader(r.Body)
		if err != nil {
			return nil, err
		}

		return d.IOReadCloser(), nil
	case "snappy":
		raw, err := io.ReadAll(r.Body)
		if err != nil {
			return nil, err
		}

		out, err := snappy.Decode(nil, raw)
		if err != nil {
			return nil, err
		}

		return bytes.NewReader(out), nil
	default:
		return r.Body, nil
	}
}

func (s *sink) currentMode() (mode, chan struct{}) {
	s.modeMu.RLock()
	defer s.modeMu.RUnlock()

	return s.mode, s.release
}

type entry struct {
	name string
	key  key
}

func (s *sink) ingest(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)

		return
	}

	body, err := decode(r)
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	var entries []entry

	sc := bufio.NewScanner(body)
	sc.Buffer(make([]byte, 0, 1<<20), 64<<20)

	for sc.Scan() {
		line := sc.Bytes()
		if len(line) == 0 {
			continue
		}

		name, k, err := s.identity(line)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		entries = append(entries, entry{name, k})
	}

	if err := sc.Err(); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	m, release := s.currentMode()

	if m.DelayMS > 0 {
		select {
		case <-time.After(time.Duration(m.DelayMS) * time.Millisecond):
		case <-r.Context().Done():
		}
	}

	switch m.Mode {
	case "hang":
		select {
		case <-release:
		case <-r.Context().Done():
		}

		s.mu.Lock()
		s.aborted++
		s.mu.Unlock()

		http.Error(w, "released", http.StatusServiceUnavailable)

		return
	case "error":
		s.mu.Lock()
		s.rejected++
		s.mu.Unlock()

		status := m.Status
		if status == 0 {
			status = http.StatusServiceUnavailable
		}

		http.Error(w, "injected failure", status)

		return
	}

	if r.Context().Err() != nil {
		s.mu.Lock()
		s.aborted++
		s.mu.Unlock()

		return
	}

	s.record(entries)
	w.WriteHeader(http.StatusOK)
}

func (s *sink) record(entries []entry) {
	s.mu.Lock()
	defer s.mu.Unlock()

	now := time.Now()
	if s.first.IsZero() {
		s.first = now
	}

	s.last = now
	s.requests++

	for _, e := range entries {
		s.events++

		c, ok := s.byName[e.name]
		if !ok {
			c = &counts{}
			s.byName[e.name] = c
		}

		c.Events++

		if s.seen[e.key] == 0 {
			c.Unique++
			s.names[e.key] = e.name
		}

		s.seen[e.key]++
	}
}

func (s *sink) stats(w http.ResponseWriter, _ *http.Request) {
	s.mu.Lock()
	byName := make(map[string]counts, len(s.byName))

	for n, c := range s.byName {
		byName[n] = *c
	}

	out := map[string]any{
		"events":        s.events,
		"unique":        int64(len(s.seen)),
		"duplicates":    s.events - int64(len(s.seen)),
		"requests":      s.requests,
		"rejected":      s.rejected,
		"aborted":       s.aborted,
		"by_name":       byName,
		"first_unix_ms": s.first.UnixMilli(),
		"last_unix_ms":  s.last.UnixMilli(),
	}
	s.mu.Unlock()

	m, _ := s.currentMode()
	out["mode"] = m

	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(out)
}

func (s *sink) keys(w http.ResponseWriter, _ *http.Request) {
	s.mu.Lock()
	defer s.mu.Unlock()

	bw := bufio.NewWriter(w)
	for k, n := range s.seen {
		fmt.Fprintf(bw, "%s\t%s\t%d\n", s.names[k], hex.EncodeToString(k[:]), n)
	}

	_ = bw.Flush()
}

func (s *sink) reset(w http.ResponseWriter, _ *http.Request) {
	s.mu.Lock()
	s.seen = map[key]uint32{}
	s.names = map[key]string{}
	s.byName = map[string]*counts{}
	s.events, s.requests, s.rejected, s.aborted = 0, 0, 0, 0
	s.first, s.last = time.Time{}, time.Time{}
	s.mu.Unlock()

	w.WriteHeader(http.StatusOK)
}

func (s *sink) setMode(w http.ResponseWriter, r *http.Request) {
	var m mode
	if err := json.NewDecoder(r.Body).Decode(&m); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	switch m.Mode {
	case "ok", "error", "hang", "down":
	default:
		http.Error(w, "unknown mode", http.StatusBadRequest)

		return
	}

	s.modeMu.Lock()
	prev := s.mode
	s.mode = m

	if prev.Mode == "hang" {
		close(s.release)
		s.release = make(chan struct{})
	}
	s.modeMu.Unlock()

	if m.Mode == "down" {
		s.stopData()
	} else if err := s.startData(); err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	w.WriteHeader(http.StatusOK)
}

func (s *sink) startData() error {
	s.srvMu.Lock()
	defer s.srvMu.Unlock()

	if s.server != nil {
		return nil
	}

	var (
		ln  net.Listener
		err error
	)

	for range 50 {
		ln, err = net.Listen("tcp", s.addr)
		if err == nil {
			break
		}

		time.Sleep(100 * time.Millisecond)
	}

	if err != nil {
		return err
	}

	srv := &http.Server{Handler: http.HandlerFunc(s.ingest), ReadHeaderTimeout: 10 * time.Second}
	s.server = srv

	go func() {
		if err := srv.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Printf("data listener: %v", err)
		}
	}()

	return nil
}

func (s *sink) stopData() {
	s.srvMu.Lock()
	defer s.srvMu.Unlock()

	if s.server == nil {
		return
	}

	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()

	_ = s.server.Shutdown(ctx)
	_ = s.server.Close()
	s.server = nil
}

func main() {
	addr := flag.String("addr", "127.0.0.1:25081", "data listen address")
	control := flag.String("control", "127.0.0.1:25082", "control listen address")
	ident := flag.String("identity", "data", "event identity: data or scrubbed")
	flag.Parse()

	s := newSink(*addr)

	switch *ident {
	case "data":
		s.identity = dataIdentity
	case "scrubbed":
		s.identity = scrubbedIdentity
	default:
		log.Fatalf("unknown identity %q", *ident)
	}
	if err := s.startData(); err != nil {
		log.Fatal(err)
	}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /stats", s.stats)
	mux.HandleFunc("GET /keys", s.keys)
	mux.HandleFunc("POST /reset", s.reset)
	mux.HandleFunc("POST /mode", s.setMode)

	log.Printf("idsink data on %s, control on %s", *addr, *control)
	log.Fatal(http.ListenAndServe(*control, mux))
}

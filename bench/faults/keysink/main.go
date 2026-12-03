// Command keysink is an http output sink for fault tests. It records every event's id and a
// configurable key so loss and duplication are exact counts, and it can refuse connections,
// fail requests, black-hole them or answer slowly on demand.
package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"compress/zlib"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/golang/snappy"
	"github.com/klauspost/compress/zstd"
)

type mode struct {
	name   string
	status int
	delay  time.Duration
	hang   chan struct{}
}

type sink struct {
	mu       sync.Mutex
	keyPaths [][]string
	ids      map[string]int
	keys     map[string]int
	byEvent  map[string]int
	lines    int
	requests int
	rejected int
	aborted  int
	mode     mode
	listener net.Listener
	addr     string
	server   *http.Server
	maxDelay time.Duration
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

func lookup(v any, path []string) string {
	for _, p := range path {
		m, ok := v.(map[string]any)
		if !ok {
			return ""
		}

		v = m[p]
	}

	switch t := v.(type) {
	case string:
		return t
	case float64:
		return strconv.FormatFloat(t, 'f', -1, 64)
	case nil:
		return ""
	default:
		b, _ := json.Marshal(t)

		return string(b)
	}
}

type parsed struct {
	id, key, name string
}

func (s *sink) parse(body io.Reader) ([]parsed, error) {
	var out []parsed

	sc := bufio.NewScanner(body)
	sc.Buffer(make([]byte, 0, 1<<20), 256<<20)

	for sc.Scan() {
		line := sc.Bytes()
		if len(line) == 0 {
			continue
		}

		var v map[string]any
		if err := json.Unmarshal(line, &v); err != nil {
			return nil, err
		}

		p := parsed{id: lookup(v, []string{"event", "id"}), name: lookup(v, []string{"event", "name"})}
		for _, path := range s.keyPaths {
			if k := lookup(v, path); k != "" {
				p.key = k

				break
			}
		}

		out = append(out, p)
	}

	return out, sc.Err()
}

func (s *sink) handle(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)

		return
	}

	s.mu.Lock()
	m := s.mode
	s.requests++
	s.mu.Unlock()

	switch m.name {
	case "fail":
		_, _ = io.Copy(io.Discard, r.Body)

		s.mu.Lock()
		s.rejected++
		s.mu.Unlock()

		w.WriteHeader(m.status)

		return
	case "hang":
		_, _ = io.Copy(io.Discard, r.Body)

		select {
		case <-m.hang:
		case <-r.Context().Done():
		}

		s.mu.Lock()
		s.aborted++
		s.mu.Unlock()

		w.WriteHeader(http.StatusServiceUnavailable)

		return
	}

	body, err := decode(r)
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	events, err := s.parse(body)
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	if m.delay > 0 {
		select {
		case <-time.After(m.delay):
		case <-r.Context().Done():
		}
	}

	if r.Context().Err() != nil {
		s.mu.Lock()
		s.aborted++
		s.mu.Unlock()

		return
	}

	s.mu.Lock()
	for _, e := range events {
		s.lines++
		s.ids[e.id]++
		s.byEvent[e.name]++

		if e.key != "" {
			s.keys[e.key]++
		}
	}
	s.mu.Unlock()

	w.WriteHeader(http.StatusOK)
}

func dups(m map[string]int) (unique, extra int) {
	for _, n := range m {
		unique++
		extra += n - 1
	}

	return unique, extra
}

func (s *sink) stats() map[string]any {
	s.mu.Lock()
	defer s.mu.Unlock()

	uid, did := dups(s.ids)
	ukey, dkey := dups(s.keys)

	return map[string]any{
		"lines":          s.lines,
		"unique_ids":     uid,
		"duplicate_ids":  did,
		"unique_keys":    ukey,
		"duplicate_keys": dkey,
		"by_event":       s.byEvent,
		"requests":       s.requests,
		"rejected":       s.rejected,
		"aborted":        s.aborted,
		"mode":           s.mode.name,
		"listening":      s.listener != nil,
	}
}

func (s *sink) listen() error {
	if s.listener != nil {
		return nil
	}

	l, err := net.Listen("tcp", s.addr)
	if err != nil {
		return err
	}

	s.listener = l
	s.server = &http.Server{Handler: http.HandlerFunc(s.handle), ReadHeaderTimeout: 10 * time.Second}

	go func(srv *http.Server, l net.Listener) {
		if err := srv.Serve(l); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Printf("serve: %v", err)
		}
	}(s.server, l)

	return nil
}

func (s *sink) unlisten() {
	if s.listener == nil {
		return
	}

	_ = s.server.Close()
	s.listener, s.server = nil, nil
}

func (s *sink) setMode(q map[string][]string) error {
	get := func(k string) string {
		if v := q[k]; len(v) > 0 {
			return v[0]
		}

		return ""
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	if s.mode.hang != nil {
		close(s.mode.hang)
	}

	next := mode{name: get("m"), status: http.StatusServiceUnavailable}
	if v := get("status"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil {
			return err
		}

		next.status = n
	}

	if v := get("delay"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil {
			return err
		}

		next.delay = d
	}

	switch next.name {
	case "", "ok":
		next.name = "ok"
	case "delay", "fail":
	case "hang":
		next.hang = make(chan struct{})
	case "refuse":
		s.unlisten()
		s.mode = next

		return nil
	default:
		return fmt.Errorf("unknown mode %q", next.name)
	}

	s.mode = next

	return s.listen()
}

func main() {
	addr := flag.String("addr", "127.0.0.1:18600", "event listen address")
	control := flag.String("control", "127.0.0.1:18601", "control listen address")
	keys := flag.String("key", "", "comma-separated dotted JSON paths; the first non-empty one is the event's key")
	flag.Parse()

	s := &sink{
		ids:     map[string]int{},
		keys:    map[string]int{},
		byEvent: map[string]int{},
		addr:    *addr,
		mode:    mode{name: "ok"},
	}

	for _, p := range strings.Split(*keys, ",") {
		if p = strings.TrimSpace(p); p != "" {
			s.keyPaths = append(s.keyPaths, strings.Split(p, "."))
		}
	}

	if err := s.listen(); err != nil {
		log.Fatal(err)
	}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /stats", func(w http.ResponseWriter, _ *http.Request) {
		_ = json.NewEncoder(w).Encode(s.stats())
	})
	mux.HandleFunc("GET /keys", func(w http.ResponseWriter, _ *http.Request) {
		s.mu.Lock()
		out := make([]string, 0, len(s.keys))
		for k, n := range s.keys {
			out = append(out, fmt.Sprintf("%s\t%d", k, n))
		}
		s.mu.Unlock()

		sort.Strings(out)
		_, _ = io.WriteString(w, strings.Join(out, "\n")+"\n")
	})
	mux.HandleFunc("POST /reset", func(w http.ResponseWriter, _ *http.Request) {
		s.mu.Lock()
		s.ids, s.keys, s.byEvent = map[string]int{}, map[string]int{}, map[string]int{}
		s.lines, s.requests, s.rejected, s.aborted = 0, 0, 0, 0
		s.mu.Unlock()
	})
	mux.HandleFunc("POST /mode", func(w http.ResponseWriter, r *http.Request) {
		if err := s.setMode(r.URL.Query()); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		_ = json.NewEncoder(w).Encode(s.stats())
	})

	srv := &http.Server{Addr: *control, Handler: mux, ReadHeaderTimeout: 10 * time.Second}
	log.Printf("keysink events on %s, control on %s", *addr, *control)
	log.Fatal(srv.ListenAndServe())
}

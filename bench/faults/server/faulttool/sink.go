package main

import (
	"bufio"
	"compress/gzip"
	"encoding/json"
	"errors"
	"flag"
	"io"
	"net"
	"net/http"
	"regexp"
	"strconv"
	"sync"
	"time"
)

var idPattern = regexp.MustCompile(`"event":\{[^{}]*?"id":"([^"]+)"`)

type idSink struct {
	mu       sync.Mutex
	ids      []string
	requests uint64
	rejected uint64
	status   int
	delay    time.Duration
	srv      *http.Server
	gen      uint64
	addr     string
}

func (s *idSink) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var body io.Reader = r.Body

	if r.Header.Get("Content-Encoding") == "gzip" {
		gz, err := gzip.NewReader(r.Body)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		body = gz
	}

	var ids []string

	sc := bufio.NewScanner(body)
	sc.Buffer(make([]byte, 1<<20), 64<<20)

	for sc.Scan() {
		if m := idPattern.FindSubmatch(sc.Bytes()); m != nil {
			ids = append(ids, string(m[1]))
		}
	}

	if err := sc.Err(); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)

		return
	}

	s.mu.Lock()
	status, delay, gen := s.status, s.delay, s.gen
	s.mu.Unlock()

	if delay > 0 {
		time.Sleep(delay)
	}

	s.mu.Lock()
	s.requests++

	if status == http.StatusOK && gen == s.gen && s.srv != nil {
		s.ids = append(s.ids, ids...)
	} else {
		s.rejected += uint64(len(ids))
	}
	s.mu.Unlock()

	w.WriteHeader(status)
}

func (s *idSink) up() error {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.srv != nil {
		return nil
	}

	ln, err := net.Listen("tcp", s.addr)
	if err != nil {
		return err
	}

	s.srv = &http.Server{Handler: s, ReadHeaderTimeout: 10 * time.Second}

	go func(srv *http.Server) {
		if err := srv.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
			panic(err)
		}
	}(s.srv)

	return nil
}

func (s *idSink) down() {
	s.mu.Lock()
	srv := s.srv
	s.srv = nil
	s.gen++
	s.mu.Unlock()

	if srv != nil {
		_ = srv.Close()
	}
}

func runSink(args []string) error {
	fs := flag.NewFlagSet("sink", flag.ExitOnError)
	addr := fs.String("addr", "127.0.0.1:19190", "address the HTTP output posts to")
	ctl := fs.String("ctl", "127.0.0.1:19191", "control address")

	if err := fs.Parse(args); err != nil {
		return err
	}

	s := &idSink{status: http.StatusOK, addr: *addr}
	if err := s.up(); err != nil {
		return err
	}

	mux := http.NewServeMux()
	mux.HandleFunc("/mode", func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		s.mu.Lock()

		if v := q.Get("status"); v != "" {
			s.status, _ = strconv.Atoi(v)
		}

		if v := q.Get("delay"); v != "" {
			s.delay, _ = time.ParseDuration(v)
		}
		s.mu.Unlock()

		switch q.Get("down") {
		case "1":
			s.down()
		case "0":
			if err := s.up(); err != nil {
				http.Error(w, err.Error(), http.StatusInternalServerError)

				return
			}
		}
	})
	mux.HandleFunc("/reset", func(_ http.ResponseWriter, _ *http.Request) {
		s.mu.Lock()
		s.ids, s.requests, s.rejected = nil, 0, 0
		s.status, s.delay = http.StatusOK, 0
		s.mu.Unlock()
	})
	mux.HandleFunc("/stats", func(w http.ResponseWriter, _ *http.Request) {
		s.mu.Lock()
		defer s.mu.Unlock()

		_ = json.NewEncoder(w).Encode(map[string]any{"requests": s.requests, "events": len(s.ids), "rejected": s.rejected})
	})
	mux.HandleFunc("/ids", func(w http.ResponseWriter, _ *http.Request) {
		s.mu.Lock()
		ids := append([]string(nil), s.ids...)
		s.mu.Unlock()

		bw := bufio.NewWriter(w)
		for _, id := range ids {
			_, _ = bw.WriteString(id)
			_ = bw.WriteByte('\n')
		}

		_ = bw.Flush()
	})

	srv := &http.Server{Addr: *ctl, Handler: mux, ReadHeaderTimeout: 10 * time.Second}

	return srv.ListenAndServe()
}

package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"compress/zlib"
	"encoding/json"
	"flag"
	"io"
	"log"
	"maps"
	"math/rand/v2"
	"net/http"
	"sort"
	"sync"
	"time"

	"github.com/golang/snappy"
	"github.com/klauspost/compress/zstd"
)

const maxLatencySamples = 2_000_000

var (
	nameKey     = []byte(`"name":"`)
	dateTimeKey = []byte(`"date_time":"`)
)

func field(line, key []byte) []byte {
	i := bytes.Index(line, key)
	if i < 0 {
		return nil
	}

	rest := line[i+len(key):]

	j := bytes.IndexByte(rest, '"')
	if j < 0 {
		return nil
	}

	return rest[:j]
}

type stats struct {
	mu        sync.Mutex
	events    int64
	bytes     int64
	first     time.Time
	last      time.Time
	latencies []float64
	seen      int64
	byEvent   map[string]int64
}

func newStats() *stats {
	return &stats{byEvent: map[string]int64{}}
}

func (s *stats) reset() {
	s.mu.Lock()
	defer s.mu.Unlock()

	s.events, s.bytes = 0, 0
	s.first, s.last = time.Time{}, time.Time{}
	s.latencies = s.latencies[:0]
	s.seen = 0
	s.byEvent = map[string]int64{}
}

func (s *stats) record(now time.Time, n int64, names []string, lat []float64) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.first.IsZero() {
		s.first = now
	}

	s.last = now
	s.bytes += n
	s.events += int64(len(names))

	for _, name := range names {
		s.byEvent[name]++
	}

	for _, l := range lat {
		s.seen++

		if len(s.latencies) < maxLatencySamples {
			s.latencies = append(s.latencies, l)
		} else if j := rand.Int64N(s.seen); j < maxLatencySamples {
			s.latencies[j] = l
		}
	}
}

func percentile(sorted []float64, p float64) float64 {
	if len(sorted) == 0 {
		return 0
	}

	idx := int(p * float64(len(sorted)-1))

	return sorted[idx]
}

func (s *stats) snapshot() map[string]any {
	s.mu.Lock()
	lat := append([]float64(nil), s.latencies...)
	byEvent := make(map[string]int64, len(s.byEvent))
	maps.Copy(byEvent, s.byEvent)
	out := map[string]any{
		"events":   s.events,
		"bytes":    s.bytes,
		"by_event": byEvent,
	}
	first, last := s.first, s.last
	s.mu.Unlock()

	sort.Float64s(lat)

	out["first_unix_ms"] = first.UnixMilli()
	out["last_unix_ms"] = last.UnixMilli()

	if span := last.Sub(first).Seconds(); span > 0 {
		out["eps"] = float64(out["events"].(int64)) / span
	} else {
		out["eps"] = 0.0
	}

	out["latency_ms"] = map[string]float64{
		"p50": percentile(lat, 0.50),
		"p95": percentile(lat, 0.95),
		"p99": percentile(lat, 0.99),
	}

	return out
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

func main() {
	addr := flag.String("addr", "127.0.0.1:18080", "listen address")
	flag.Parse()

	st := newStats()

	mux := http.NewServeMux()
	mux.HandleFunc("GET /stats", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(st.snapshot())
	})
	mux.HandleFunc("GET /count", func(w http.ResponseWriter, _ *http.Request) {
		st.mu.Lock()
		events := st.events
		st.mu.Unlock()

		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]int64{"events": events})
	})
	mux.HandleFunc("POST /reset", func(w http.ResponseWriter, _ *http.Request) {
		st.reset()
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost {
			w.WriteHeader(http.StatusMethodNotAllowed)

			return
		}

		body, err := decode(r)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		var (
			names []string
			lat   []float64
			n     int64
		)

		sc := bufio.NewScanner(body)
		sc.Buffer(make([]byte, 0, 1<<20), 64<<20)

		for sc.Scan() {
			line := sc.Bytes()
			if len(line) == 0 {
				continue
			}

			n += int64(len(line)) + 1

			if !bytes.HasPrefix(line, []byte(`{"event":{`)) {
				http.Error(w, "line does not start with the event field", http.StatusBadRequest)

				return
			}

			names = append(names, string(field(line, nameKey)))

			if ts, err := time.Parse(time.RFC3339Nano, string(field(line, dateTimeKey))); err == nil {
				lat = append(lat, float64(time.Since(ts).Microseconds())/1000)
			}
		}

		if err := sc.Err(); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		st.record(time.Now(), n, names, lat)
		w.WriteHeader(http.StatusOK)
	})

	log.Printf("bench sink listening on %s", *addr)
	log.Fatal(http.ListenAndServe(*addr, mux))
}

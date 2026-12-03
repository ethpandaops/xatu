// Command faultproxy is a reverse proxy that injects HTTP faults into the requests it forwards.
//
// POST /__fault?mode=ok|5xx|404|delay|reset&rate=0.3&ms=2000&match=REGEX sets the fault: requests whose path
// matches REGEX fail with probability rate (5xx: 500, 404: 404, reset: connection closed without a response,
// delay: forwarded after ms milliseconds). GET /__fault returns the counts of forwarded and faulted requests.
package main

import (
	"bytes"
	"encoding/json"
	"flag"
	"io"
	"log"
	"math/rand/v2"
	"net/http"
	"net/http/httputil"
	"net/url"
	"regexp"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

type fault struct {
	mode  string
	rate  float64
	delay time.Duration
	match *regexp.Regexp
}

func main() {
	listen := flag.String("addr", "127.0.0.1:19160", "listen address")
	upstream := flag.String("upstream", "http://127.0.0.1:19142", "upstream base URL")
	flag.Parse()

	target, err := url.Parse(*upstream)
	if err != nil {
		log.Fatal(err)
	}

	proxy := httputil.NewSingleHostReverseProxy(target)

	var (
		mu        sync.RWMutex
		current   = fault{mode: "ok", match: regexp.MustCompile(".")}
		forwarded atomic.Int64
		faulted   atomic.Int64
	)

	http.HandleFunc("/__fault", func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet {
			_ = json.NewEncoder(w).Encode(map[string]int64{"forwarded": forwarded.Load(), "faulted": faulted.Load()})

			return
		}

		q := r.URL.Query()
		next := fault{mode: q.Get("mode"), rate: 1, match: regexp.MustCompile(".")}

		if v := q.Get("rate"); v != "" {
			next.rate, _ = strconv.ParseFloat(v, 64)
		}

		if v := q.Get("ms"); v != "" {
			ms, _ := strconv.Atoi(v)
			next.delay = time.Duration(ms) * time.Millisecond
		}

		if v := q.Get("match"); v != "" {
			re, err := regexp.Compile(v)
			if err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)

				return
			}

			next.match = re
		}

		mu.Lock()
		current = next
		mu.Unlock()
	})

	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		mu.RLock()
		f := current
		mu.RUnlock()

		if f.mode != "ok" && f.match.MatchString(r.URL.Path) && rand.Float64() < f.rate {
			faulted.Add(1)

			switch f.mode {
			case "5xx":
				http.Error(w, `{"code":500,"message":"injected fault"}`, http.StatusInternalServerError)

				return
			case "404":
				http.Error(w, `{"code":404,"message":"NOT_FOUND: injected fault"}`, http.StatusNotFound)

				return
			case "reset":
				if hj, ok := w.(http.Hijacker); ok {
					if conn, _, err := hj.Hijack(); err == nil {
						_ = conn.Close()
					}
				}

				return
			case "delay":
				time.Sleep(f.delay)
			}
		}

		body, err := io.ReadAll(r.Body)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		r.Body = io.NopCloser(bytes.NewReader(body))
		r.ContentLength = int64(len(body))

		forwarded.Add(1)
		proxy.ServeHTTP(w, r)
	})

	log.Printf("proxying %s to %s", *listen, *upstream)
	log.Fatal(http.ListenAndServe(*listen, nil))
}

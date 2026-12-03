package main

import (
	"bufio"
	"compress/gzip"
	"flag"
	"io"
	"net/http"
	"os"
	"sync"
)

func capture(args []string) error {
	fs := flag.NewFlagSet("capture", flag.ExitOnError)
	addr := fs.String("addr", "127.0.0.1:18090", "listen address")
	out := fs.String("out", "events.ndjson", "output file")
	_ = fs.Parse(args)

	f, err := os.Create(*out)
	if err != nil {
		return err
	}
	defer f.Close()

	var mu sync.Mutex

	w := bufio.NewWriter(f)

	return http.ListenAndServe(*addr, http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		var body io.Reader = r.Body

		if r.Header.Get("Content-Encoding") == "gzip" {
			gz, err := gzip.NewReader(r.Body)
			if err != nil {
				http.Error(rw, err.Error(), http.StatusBadRequest)

				return
			}

			body = gz
		}

		raw, err := io.ReadAll(body)
		if err != nil {
			http.Error(rw, err.Error(), http.StatusBadRequest)

			return
		}

		mu.Lock()
		_, _ = w.Write(raw)

		if len(raw) > 0 && raw[len(raw)-1] != '\n' {
			_ = w.WriteByte('\n')
		}

		_ = w.Flush()
		mu.Unlock()
	}))
}

package main

import (
	"bufio"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"strconv"
	"strings"
)

type tallyResult struct {
	Offered          int `json:"offered"`
	Acked            int `json:"acked"`
	Delivered        int `json:"delivered"`
	DeliveredUnique  int `json:"delivered_unique"`
	Duplicated       int `json:"duplicated"`
	LostAcked        int `json:"lost_acked"`
	LostOffered      int `json:"lost_offered"`
	DeliveredUnacked int `json:"delivered_unacked"`
	Foreign          int `json:"foreign"`
}

func runTally(args []string) error {
	fs := flag.NewFlagSet("tally", flag.ExitOnError)
	logPath := fs.String("log", "requests.log", "request log written by load")
	prefix := fs.String("prefix", "run", "event id prefix used by load")
	delivered := fs.String("delivered", "", "file with one delivered event id per line")

	if err := fs.Parse(args); err != nil {
		return err
	}

	ackedBy := map[uint64]bool{}

	lf, err := os.Open(*logPath)
	if err != nil {
		return err
	}
	defer lf.Close()

	sc := bufio.NewScanner(lf)
	for sc.Scan() {
		var first, count uint64

		var code string

		if _, err := fmt.Sscanf(sc.Text(), "%d %d %s", &first, &count, &code); err != nil {
			return fmt.Errorf("bad log line %q: %w", sc.Text(), err)
		}

		for i := first; i < first+count; i++ {
			ackedBy[i] = code == "ok"
		}
	}

	res := tallyResult{Offered: len(ackedBy)}

	for _, ok := range ackedBy {
		if ok {
			res.Acked++
		}
	}

	seen := map[uint64]int{}

	df, err := os.Open(*delivered)
	if err != nil {
		return err
	}
	defer df.Close()

	sc = bufio.NewScanner(df)
	for sc.Scan() {
		id, ok := strings.CutPrefix(sc.Text(), *prefix+"-")
		if !ok {
			res.Foreign++

			continue
		}

		n, err := strconv.ParseUint(id, 10, 64)
		if err != nil {
			res.Foreign++

			continue
		}

		res.Delivered++
		seen[n]++
	}

	res.DeliveredUnique = len(seen)

	for n, c := range seen {
		res.Duplicated += c - 1

		acked, offered := ackedBy[n]
		if !offered {
			res.Foreign++

			continue
		}

		if !acked {
			res.DeliveredUnacked++
		}
	}

	for n, acked := range ackedBy {
		if seen[n] == 0 {
			res.LostOffered++

			if acked {
				res.LostAcked++
			}
		}
	}

	return json.NewEncoder(os.Stdout).Encode(res)
}

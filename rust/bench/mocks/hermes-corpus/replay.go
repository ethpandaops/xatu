package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"net"
	"os"
	"os/signal"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

const tsPrefix = `{"Timestamp":"`

func loadLines(path string) ([][]byte, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}

	var lines [][]byte

	for _, l := range bytes.Split(raw, []byte{'\n'}) {
		if len(l) == 0 {
			continue
		}

		lines = append(lines, l)
	}

	if len(lines) == 0 {
		return nil, fmt.Errorf("%s is empty", path)
	}

	return lines, nil
}

type clock struct {
	v atomic.Pointer[[]byte]
}

func (c *clock) run(stop <-chan struct{}) {
	t := time.NewTicker(time.Millisecond)
	defer t.Stop()

	for {
		now := []byte(time.Now().UTC().Format(timeLayout))
		c.v.Store(&now)

		select {
		case <-stop:
			return
		case <-t.C:
		}
	}
}

func replay(args []string) error {
	fs := flag.NewFlagSet("replay", flag.ExitOnError)
	addr := fs.String("addr", "127.0.0.1:9600", "cl-mimicry input address")
	in := fs.String("in", "corpus.ndjson", "corpus file")
	rate := fs.Float64("rate", 0, "events per second (0 = as fast as possible)")
	duration := fs.Duration("duration", 0, "stop after this long (0 = one pass, or forever with -loop)")
	loop := fs.Bool("loop", false, "replay the corpus repeatedly")
	retime := fs.Bool("retime", true, "stamp each event with the send time")
	conns := fs.Int("conns", 1, "parallel connections")
	_ = fs.Parse(args)

	lines, err := loadLines(*in)
	if err != nil {
		return err
	}

	for _, l := range lines {
		if *retime && (len(l) < len(tsPrefix)+len(timeLayout) || !bytes.HasPrefix(l, []byte(tsPrefix))) {
			return fmt.Errorf("corpus lines must start with %s<%d byte timestamp>", tsPrefix, len(timeLayout))
		}
	}

	stop := make(chan struct{})

	var once sync.Once

	halt := func() { once.Do(func() { close(stop) }) }

	var c clock

	go c.run(stop)

	sigs := make(chan os.Signal, 1)
	signal.Notify(sigs, syscall.SIGTERM, syscall.SIGINT)

	go func() {
		<-sigs
		halt()
	}()

	if *duration > 0 {
		go func() {
			select {
			case <-time.After(*duration):
				halt()
			case <-stop:
			}
		}()
	}

	var (
		sent      atomic.Int64
		sentBytes atomic.Int64
		wg        sync.WaitGroup
		errs      = make(chan error, *conns)
	)

	begin := time.Now()

	for w := range *conns {
		conn, err := net.Dial("tcp", *addr)
		if err != nil {
			return err
		}

		wg.Add(1)

		go func() {
			defer wg.Done()
			defer conn.Close()

			bw := bufio.NewWriterSize(conn, 1<<20)
			perConn := *rate / float64(*conns)
			interval := 10 * time.Millisecond
			budget := 0.0
			next := time.Now()
			i := w * len(lines) / *conns

			for {
				select {
				case <-stop:
					errs <- bw.Flush()

					return
				default:
				}

				batch := len(lines)
				if perConn > 0 {
					now := time.Now()
					if now.Before(next) {
						_ = bw.Flush()
						time.Sleep(next.Sub(now))
					}

					next = next.Add(interval)
					budget += perConn * interval.Seconds()
					batch = int(budget)
					budget -= float64(batch)
				}

				for range batch {
					if i >= len(lines) {
						if !*loop && *duration == 0 {
							errs <- bw.Flush()

							return
						}

						i = 0
					}

					l := lines[i]
					i++

					var werr error
					if *retime {
						_, _ = bw.Write(l[:len(tsPrefix)])
						_, _ = bw.Write(*c.v.Load())
						_, werr = bw.Write(l[len(tsPrefix)+len(timeLayout):])
					} else {
						_, werr = bw.Write(l)
					}

					if werr == nil {
						werr = bw.WriteByte('\n')
					}

					if werr != nil {
						errs <- werr

						return
					}

					sent.Add(1)
					sentBytes.Add(int64(len(l) + 1))
				}
			}
		}()
	}

	wg.Wait()

	elapsed := time.Since(begin).Seconds()
	close(errs)

	for err := range errs {
		if err != nil {
			fmt.Fprintln(os.Stderr, "replay:", err)
		}
	}

	out, _ := json.Marshal(map[string]any{
		"sent":    sent.Load(),
		"bytes":   sentBytes.Load(),
		"seconds": elapsed,
		"eps":     float64(sent.Load()) / elapsed,
	})
	fmt.Println(string(out))

	return nil
}

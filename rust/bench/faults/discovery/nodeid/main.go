// Command nodeid reads enr/enode strings from stdin and prints the node id the server stores for each.
package main

import (
	"bufio"
	"fmt"
	"os"

	"github.com/ethpandaops/xatu/pkg/server/persistence/node"
)

func main() {
	sc := bufio.NewScanner(os.Stdin)
	sc.Buffer(make([]byte, 0, 1<<16), 1<<20)

	for sc.Scan() {
		if sc.Text() == "" {
			continue
		}

		r, err := node.Parse(sc.Text())
		if err != nil || r.NodeID == nil {
			fmt.Fprintf(os.Stderr, "parse %q: %v\n", sc.Text(), err)

			continue
		}

		fmt.Println(*r.NodeID)
	}
}

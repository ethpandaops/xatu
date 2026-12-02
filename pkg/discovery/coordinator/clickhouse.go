package coordinator

import (
	"context"
	"fmt"
	"time"

	"github.com/ClickHouse/ch-go"
	"github.com/ClickHouse/ch-go/chpool"
	"github.com/ClickHouse/ch-go/proto"
	coreenr "github.com/ethpandaops/ethcore/pkg/ethereum/node/enr"

	chwriter "github.com/ethpandaops/xatu/pkg/clickhouse"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const createNodeRecordTable = `CREATE TABLE IF NOT EXISTS discovery_node_record (
	enr String,
	consensus UInt8,
	dial_attempts UInt32,
	last_dial_time DateTime64(3),
	last_connect_time DateTime64(3),
	version UInt64
) ENGINE = ReplacingMergeTree(version) ORDER BY enr`

// selectStaleNodeRecords mirrors the xatu server coordinator: records not
// dialed in the last minute, not connected in the last day, and dialed fewer
// than 1000 times in a row.
const selectStaleNodeRecords = `SELECT enr, dial_attempts, last_connect_time
FROM discovery_node_record FINAL
WHERE consensus = {consensus:UInt8}
	AND dial_attempts < 1000
	AND last_dial_time < now64(3) - INTERVAL 1 MINUTE
	AND last_connect_time < now64(3) - INTERVAL 1 DAY
ORDER BY last_dial_time
LIMIT {max_records:UInt32}`

type nodeRecordRow struct {
	enr          string
	consensus    bool
	dialAttempts uint32
	lastDial     time.Time
	lastConnect  time.Time
}

type clickHouseStore struct {
	config *Config
	pool   *chpool.Pool
}

func newClickHouseStore(ctx context.Context, config *Config) (*clickHouseStore, error) {
	options, err := chwriter.ClientOptions(config.ClickHouse.DSN)
	if err != nil {
		return nil, fmt.Errorf("parsing clickhouse dsn: %w", err)
	}

	pool, err := chpool.Dial(ctx, chpool.Options{ClientOptions: options})
	if err != nil {
		return nil, fmt.Errorf("connecting to clickhouse: %w", err)
	}

	if err := pool.Do(ctx, ch.Query{Body: createNodeRecordTable}); err != nil {
		pool.Close()

		return nil, fmt.Errorf("creating discovery_node_record table: %w", err)
	}

	return &clickHouseStore{config: config, pool: pool}, nil
}

func (s *clickHouseStore) Start(context.Context) error {
	return nil
}

func (s *clickHouseStore) Stop(context.Context) error {
	s.pool.Close()

	return nil
}

// HandleNewNodeRecord inserts the record at version 0, so a record that has
// already been dialed keeps its newer row.
func (s *clickHouseStore) HandleNewNodeRecord(ctx context.Context, record *string) error {
	parsed, err := coreenr.Parse(*record)
	if err != nil {
		return nil //nolint:nilerr // unparseable records are skipped, as the xatu server coordinator does
	}

	return s.write(ctx, 0, nodeRecordRow{
		enr:         parsed.Enr,
		consensus:   parsed.ETH2 != nil,
		lastDial:    time.Unix(0, 0),
		lastConnect: time.Unix(0, 0),
	})
}

func (s *clickHouseStore) ListStaleExecutionNodeRecords(ctx context.Context) ([]string, error) {
	return s.checkout(ctx, false, s.config.ConcurrentExecutionPeers)
}

func (s *clickHouseStore) ListStaleConsensusNodeRecords(ctx context.Context) ([]string, error) {
	return s.checkout(ctx, true, s.config.ConcurrentConsensusPeers)
}

func (s *clickHouseStore) HandleExecutionNodeRecordStatus(ctx context.Context, status *xatu.ExecutionNodeStatus) error {
	return s.connected(ctx, status.GetNodeRecord(), false)
}

func (s *clickHouseStore) HandleConsensusNodeRecordStatus(ctx context.Context, status *xatu.ConsensusNodeStatus) error {
	return s.connected(ctx, status.GetNodeRecord(), true)
}

func (s *clickHouseStore) checkout(ctx context.Context, consensus bool, limit int32) ([]string, error) {
	var (
		enrs         proto.ColStr
		dialAttempts proto.ColUInt32
		lastConnect  = new(proto.ColDateTime64).WithPrecision(proto.PrecisionMilli)
		now          = time.Now()
		rows         []nodeRecordRow
	)

	if err := s.pool.Do(ctx, ch.Query{
		Body:       selectStaleNodeRecords,
		Parameters: ch.Parameters(map[string]any{"consensus": boolToUInt8(consensus), "max_records": limit}),
		Result: proto.Results{
			{Name: "enr", Data: &enrs},
			{Name: "dial_attempts", Data: &dialAttempts},
			{Name: "last_connect_time", Data: lastConnect},
		},
		OnResult: func(_ context.Context, _ proto.Block) error {
			for i := 0; i < enrs.Rows(); i++ {
				rows = append(rows, nodeRecordRow{
					enr:          enrs.Row(i),
					consensus:    consensus,
					dialAttempts: dialAttempts.Row(i) + 1,
					lastDial:     now,
					lastConnect:  lastConnect.Row(i),
				})
			}

			return nil
		},
	}); err != nil {
		return nil, fmt.Errorf("reading stale node records: %w", err)
	}

	stale := make([]string, 0, len(rows))
	for _, row := range rows {
		stale = append(stale, row.enr)
	}

	if len(rows) == 0 {
		return stale, nil
	}

	if err := s.write(ctx, uint64(now.UnixNano()), rows...); err != nil {
		return nil, err
	}

	return stale, nil
}

func (s *clickHouseStore) connected(ctx context.Context, enr string, consensus bool) error {
	now := time.Now()

	return s.write(ctx, uint64(now.UnixNano()), nodeRecordRow{
		enr:         enr,
		consensus:   consensus,
		lastDial:    now,
		lastConnect: now,
	})
}

func (s *clickHouseStore) write(ctx context.Context, version uint64, rows ...nodeRecordRow) error {
	var (
		enrs         proto.ColStr
		consensus    proto.ColUInt8
		dialAttempts proto.ColUInt32
		lastDial     = new(proto.ColDateTime64).WithPrecision(proto.PrecisionMilli)
		lastConnect  = new(proto.ColDateTime64).WithPrecision(proto.PrecisionMilli)
		versions     proto.ColUInt64
	)

	for _, row := range rows {
		enrs.Append(row.enr)
		consensus.Append(boolToUInt8(row.consensus))
		dialAttempts.Append(row.dialAttempts)
		lastDial.Append(row.lastDial)
		lastConnect.Append(row.lastConnect)
		versions.Append(version)
	}

	if err := s.pool.Do(ctx, ch.Query{
		Body: "INSERT INTO discovery_node_record " +
			"(enr, consensus, dial_attempts, last_dial_time, last_connect_time, version) VALUES",
		Input: proto.Input{
			{Name: "enr", Data: &enrs},
			{Name: "consensus", Data: &consensus},
			{Name: "dial_attempts", Data: &dialAttempts},
			{Name: "last_dial_time", Data: lastDial},
			{Name: "last_connect_time", Data: lastConnect},
			{Name: "version", Data: &versions},
		},
	}); err != nil {
		return fmt.Errorf("writing node records: %w", err)
	}

	return nil
}

func boolToUInt8(v bool) uint8 {
	if v {
		return 1
	}

	return 0
}

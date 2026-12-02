package coordinator

import (
	"context"
	"fmt"
	"time"

	"github.com/ClickHouse/ch-go"
	"github.com/ClickHouse/ch-go/chpool"
	"github.com/ClickHouse/ch-go/proto"
	"google.golang.org/protobuf/encoding/protojson"

	chwriter "github.com/ethpandaops/xatu/pkg/clickhouse"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const createCannonLocationTable = `CREATE TABLE IF NOT EXISTS cannon_location (
	network_id String,
	type String,
	value String,
	version UInt64
) ENGINE = ReplacingMergeTree(version) ORDER BY (network_id, type)`

type clickHouseStore struct {
	pool *chpool.Pool
}

func newClickHouseStore(ctx context.Context, config *ClickHouseConfig) (*clickHouseStore, error) {
	options, err := chwriter.ClientOptions(config.DSN)
	if err != nil {
		return nil, fmt.Errorf("parsing clickhouse dsn: %w", err)
	}

	pool, err := chpool.Dial(ctx, chpool.Options{ClientOptions: options})
	if err != nil {
		return nil, fmt.Errorf("connecting to clickhouse: %w", err)
	}

	if err := pool.Do(ctx, ch.Query{Body: createCannonLocationTable}); err != nil {
		pool.Close()

		return nil, fmt.Errorf("creating cannon_location table: %w", err)
	}

	return &clickHouseStore{pool: pool}, nil
}

func (s *clickHouseStore) GetCannonLocation(ctx context.Context, typ xatu.CannonType, networkID string) (*xatu.CannonLocation, error) {
	var value proto.ColStr

	if err := s.pool.Do(ctx, ch.Query{
		Body: "SELECT value FROM cannon_location WHERE network_id = {network_id:String} AND type = {type:String} " +
			"ORDER BY version DESC LIMIT 1",
		Parameters: ch.Parameters(map[string]any{"network_id": networkID, "type": typ.String()}),
		Result:     proto.Results{{Name: "value", Data: &value}},
	}); err != nil {
		return nil, fmt.Errorf("reading cannon location: %w", err)
	}

	if value.Rows() == 0 {
		return nil, nil //nolint:nilnil // no stored location yet, as the grpc coordinator reports it
	}

	location := &xatu.CannonLocation{}
	if err := protojson.Unmarshal([]byte(value.Row(0)), location); err != nil {
		return nil, fmt.Errorf("decoding cannon location: %w", err)
	}

	return location, nil
}

func (s *clickHouseStore) UpsertCannonLocationRequest(ctx context.Context, location *xatu.CannonLocation) error {
	encoded, err := protojson.Marshal(location)
	if err != nil {
		return fmt.Errorf("encoding cannon location: %w", err)
	}

	var (
		networkID, typ, value proto.ColStr
		version               proto.ColUInt64
	)

	networkID.Append(location.GetNetworkId())
	typ.Append(location.GetType().String())
	value.Append(string(encoded))
	version.Append(uint64(time.Now().UnixNano()))

	if err := s.pool.Do(ctx, ch.Query{
		Body: "INSERT INTO cannon_location (network_id, type, value, version) VALUES",
		Input: proto.Input{
			{Name: "network_id", Data: &networkID},
			{Name: "type", Data: &typ},
			{Name: "value", Data: &value},
			{Name: "version", Data: &version},
		},
	}); err != nil {
		return fmt.Errorf("writing cannon location: %w", err)
	}

	return nil
}

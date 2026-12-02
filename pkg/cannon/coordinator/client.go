package coordinator

import (
	"context"
	"errors"
	"fmt"
	"net"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/encoding/gzip"
	"google.golang.org/grpc/metadata"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// Coordinator keeps the position of each cannon deriver.
type Coordinator interface {
	// GetCannonLocation returns nil when no location is stored yet.
	GetCannonLocation(ctx context.Context, typ xatu.CannonType, networkID string) (*xatu.CannonLocation, error)
	UpsertCannonLocationRequest(ctx context.Context, location *xatu.CannonLocation) error
}

// New returns the coordinator selected by config.Type.
func New(ctx context.Context, config *Config, log observability.ContextualLogger) (Coordinator, error) {
	if config == nil {
		return nil, errors.New("config is required")
	}

	if err := config.Validate(); err != nil {
		return nil, err
	}

	if config.Type == TypeClickHouse {
		return newClickHouseStore(ctx, &config.ClickHouse)
	}

	return newClient(config, log)
}

type Client struct {
	config *Config
	log    observability.ContextualLogger

	conn *grpc.ClientConn
	pb   xatu.CoordinatorClient
}

func newClient(config *Config, log observability.ContextualLogger) (*Client, error) {
	opts := []grpc.DialOption{
		observability.GRPCClientOption(),
	}

	if config.TLS {
		host, _, err := net.SplitHostPort(config.Address)
		if err != nil {
			return nil, fmt.Errorf("fail to get host from address: %v", err)
		}

		opts = append(opts, grpc.WithTransportCredentials(credentials.NewClientTLSFromCert(nil, host)))
	} else {
		opts = append(opts, grpc.WithTransportCredentials(insecure.NewCredentials()))
	}

	conn, err := grpc.Dial(config.Address, opts...)
	if err != nil {
		return nil, fmt.Errorf("fail to dial: %v", err)
	}

	pbClient := xatu.NewCoordinatorClient(conn)

	return &Client{
		config: config,
		log:    log,
		conn:   conn,
		pb:     pbClient,
	}, nil
}

func (c *Client) Start(ctx context.Context) error {
	return nil
}

func (c *Client) Stop(ctx context.Context) error {
	if err := c.conn.Close(); err != nil {
		return err
	}

	return nil
}

func (c *Client) GetCannonLocation(ctx context.Context, typ xatu.CannonType, networkID string) (*xatu.CannonLocation, error) {
	req := xatu.GetCannonLocationRequest{
		Type:      typ,
		NetworkId: networkID,
	}

	md := metadata.New(c.config.Headers)
	ctx = metadata.NewOutgoingContext(ctx, md)

	res, err := c.pb.GetCannonLocation(ctx, &req, grpc.UseCompressor(gzip.Name))
	if err != nil {
		return nil, err
	}

	return res.Location, nil
}

func (c *Client) UpsertCannonLocationRequest(ctx context.Context, location *xatu.CannonLocation) error {
	req := xatu.UpsertCannonLocationRequest{
		Location: location,
	}

	md := metadata.New(c.config.Headers)
	ctx = metadata.NewOutgoingContext(ctx, md)

	_, err := c.pb.UpsertCannonLocation(ctx, &req, grpc.UseCompressor(gzip.Name))
	if err != nil {
		return err
	}

	return nil
}

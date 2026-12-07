package stdout

import (
	"context"
	"errors"

	"github.com/ethpandaops/xatu/v2/pkg/observability"
	"github.com/ethpandaops/xatu/v2/pkg/processor"
	"github.com/ethpandaops/xatu/v2/pkg/proto/xatu"
)

const SinkType = "stdout"

type StdOut struct {
	name   string
	config *Config
	log    observability.ContextualLogger
	proc   *processor.BatchItemProcessor[xatu.DecoratedEvent]
	filter xatu.EventFilter
}

func New(name string, config *Config, log observability.ContextualLogger, filterConfig *xatu.EventFilterConfig, shippingMethod processor.ShippingMethod) (*StdOut, error) {
	if config == nil {
		return nil, errors.New("config is required")
	}

	if err := config.Validate(); err != nil {
		return nil, err
	}

	exporter, err := NewItemExporter(name, config, log)
	if err != nil {
		return nil, err
	}

	filter, err := xatu.NewEventFilter(filterConfig)
	if err != nil {
		return nil, err
	}

	proc, err := processor.NewBatchItemProcessor[xatu.DecoratedEvent](
		exporter,
		xatu.ImplementationLower()+"_output_"+SinkType+"_"+name,
		log,
		processor.WithShippingMethod(shippingMethod),
	)
	if err != nil {
		return nil, err
	}

	return &StdOut{
		name:   name,
		config: config,
		log:    log,
		proc:   proc,
		filter: filter,
	}, nil
}

func (h *StdOut) Name() string {
	return h.name
}

func (h *StdOut) Type() string {
	return SinkType
}

func (h *StdOut) Start(ctx context.Context) error {
	h.proc.Start(ctx)

	return nil
}

func (h *StdOut) Stop(ctx context.Context) error {
	return h.proc.Shutdown(ctx)
}

func (h *StdOut) HandleNewDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	shouldBeDropped, err := h.filter.ShouldBeDropped(event)
	if err != nil {
		return err
	}

	if shouldBeDropped {
		return nil
	}

	return h.proc.Write(ctx, []*xatu.DecoratedEvent{event})
}

func (h *StdOut) HandleNewDecoratedEvents(ctx context.Context, events []*xatu.DecoratedEvent) error {
	filtered := []*xatu.DecoratedEvent{}

	for _, event := range events {
		shouldBeDropped, err := h.filter.ShouldBeDropped(event)
		if err != nil {
			return err
		}

		if !shouldBeDropped {
			filtered = append(filtered, event)
		}
	}

	return h.proc.Write(ctx, filtered)
}

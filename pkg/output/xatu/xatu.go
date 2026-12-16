package xatu

import (
	"context"
	"errors"
	"strings"

	"github.com/ethpandaops/xatu/v2/pkg/observability"
	"github.com/ethpandaops/xatu/v2/pkg/processor"
	"github.com/ethpandaops/xatu/v2/pkg/proto/xatu"
)

const SinkType = "xatu"

// Admission describes the result of a single event at this output's queue.
type Admission uint8

const (
	AdmissionUnknown Admission = iota
	AdmissionAdmitted
	AdmissionFiltered
	AdmissionRejected
)

type Xatu struct {
	name     string
	config   *Config
	log      observability.ContextualLogger
	proc     *processor.BatchItemProcessor[xatu.DecoratedEvent]
	exporter *ItemExporter
	filter   xatu.EventFilter
	async    bool
}

func New(name string, config *Config, log observability.ContextualLogger, filterConfig *xatu.EventFilterConfig, shippingMethod processor.ShippingMethod) (*Xatu, error) {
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

	proc, err := processor.NewBatchItemProcessor[xatu.DecoratedEvent](&exporter,
		xatu.ImplementationLower()+"_output_"+SinkType+"_"+name,
		log,
		processor.WithMaxQueueSize(config.MaxQueueSize),
		processor.WithBatchTimeout(config.BatchTimeout),
		processor.WithExportTimeout(config.ExportTimeout),
		processor.WithMaxExportBatchSize(config.MaxExportBatchSize),
		processor.WithShippingMethod(shippingMethod),
		processor.WithWorkers(config.Workers),
	)
	if err != nil {
		return nil, err
	}

	return &Xatu{
		name:     name,
		exporter: &exporter,
		config:   config,
		log:      log,
		proc:     proc,
		filter:   filter,
		async:    shippingMethod == processor.ShippingMethodAsync,
	}, nil
}

func (h *Xatu) Type() string {
	return SinkType
}

func (h *Xatu) Name() string {
	return h.name
}

func (h *Xatu) Start(ctx context.Context) error {
	h.proc.Start(ctx)

	return nil
}

func (h *Xatu) Stop(ctx context.Context) error {
	return h.proc.Shutdown(ctx)
}

func (h *Xatu) HandleNewDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	_, err := h.AdmitDecoratedEvent(ctx, event)

	return err
}

// AdmitDecoratedEvent distinguishes filtering and queue rejection from a handoff.
// A synchronous write can fail after enqueueing, so its export result is opaque
// to callers accounting for queue admission.
func (h *Xatu) AdmitDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) (Admission, error) {
	shouldBeDropped, err := h.filter.ShouldBeDropped(event)
	if err != nil {
		return AdmissionRejected, err
	}

	if shouldBeDropped {
		return AdmissionFiltered, nil
	}

	if err := h.proc.Write(ctx, []*xatu.DecoratedEvent{event}); err != nil {
		if h.async || errors.Is(err, processor.ErrQueueFull) || errors.Is(err, processor.ErrShuttingDown) {
			return AdmissionRejected, err
		}

		return AdmissionUnknown, err
	}

	if h.async {
		return AdmissionAdmitted, nil
	}

	return AdmissionUnknown, nil
}

func (h *Xatu) HandleNewDecoratedEvents(ctx context.Context, events []*xatu.DecoratedEvent) error {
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

// SetAuthorization replaces any configured authorization header, whatever its case, with val.
// It must be called before Start.
func (h *Xatu) SetAuthorization(val string) {
	headers := map[string]string{"authorization": val}

	for key, value := range h.exporter.headers {
		if !strings.EqualFold(key, "authorization") {
			headers[key] = value
		}
	}

	h.exporter.headers = headers
}

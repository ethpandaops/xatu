// Package otlp receives client telemetry events as OTLP logs and turns each
// event into its own typed Xatu event through converters registered by event
// name and schema version. It also receives OTLP metrics and turns each data
// point of an allowlisted metric into a Xatu event.
package otlp

import (
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"mime"
	"net"
	"net/http"
	"time"

	"github.com/google/uuid"
	collectorlogs "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	collectormetrics "go.opentelemetry.io/proto/otlp/collector/metrics/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	_ "google.golang.org/grpc/encoding/gzip"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const (
	// LogsPath is the OTLP/HTTP logs path.
	LogsPath = "/v1/logs"
	// MetricsPath is the OTLP/HTTP metrics path.
	MetricsPath = "/v1/metrics"

	maxRequestBytes   = 16 << 20
	protobufMediaType = "application/x-protobuf"
)

// Converter turns telemetry events of one event name and schema version into
// typed Xatu events.
type Converter struct {
	EventName     string
	SchemaVersion string
	// Convert sets event.Event.Name and event.Data from record. An error
	// rejects the record.
	Convert func(record *Record, event *xatu.DecoratedEvent) error
}

// MetaFunc returns the client metadata of new events, or an error while it is
// not yet available.
type MetaFunc func(ctx context.Context) (*xatu.ClientMeta, error)

// Admission describes the result of handing a record to the Sentry outputs.
type Admission uint8

const (
	AdmissionUnknown     Admission = iota // An output may have acted without reporting admission.
	AdmissionAdmitted                     // All applicable outputs admitted the record.
	AdmissionFiltered                     // All outputs intentionally ignored the record.
	AdmissionRejected                     // The record failed before any output could act.
	AdmissionUnavailable                  // Like AdmissionRejected, with a transient failure.
	AdmissionIncomplete                   // An output rejected the record and another may have acted.
)

// EmitFunc hands a converted event to the Sentry outputs and reports its admission.
type EmitFunc func(ctx context.Context, event *xatu.DecoratedEvent) Admission

type converterKey struct {
	eventName     string
	schemaVersion string
}

// Receiver serves OTLP LogsService and MetricsService over gRPC and their
// OTLP/HTTP protobuf equivalents.
//
// A record whose event name and schema version have no converter is accepted
// and discarded. Conversion and output rejections are reported through partial
// success. Transient failures can fail the whole request as unavailable if no
// output can have acted on it.
type Receiver struct {
	collectorlogs.UnimplementedLogsServiceServer

	log        observability.ContextualLogger
	config     *Config
	meta       MetaFunc
	emit       EmitFunc
	metrics    *Metrics
	converters map[converterKey]Converter

	grpcServer *grpc.Server
	httpServer *http.Server
}

// NewReceiver returns a receiver for converters, which must not repeat an
// event name and schema version.
func NewReceiver(log observability.ContextualLogger, config *Config, meta MetaFunc, emit EmitFunc, metrics *Metrics, converters ...Converter) (*Receiver, error) {
	r := &Receiver{
		log:        log.WithField("module", "sentry/otlp"),
		config:     config,
		meta:       meta,
		emit:       emit,
		metrics:    metrics,
		converters: make(map[converterKey]Converter, len(converters)),
	}

	for _, c := range converters {
		key := converterKey{eventName: c.EventName, schemaVersion: c.SchemaVersion}
		if _, ok := r.converters[key]; ok {
			return nil, fmt.Errorf("duplicate converter for %s %s", c.EventName, c.SchemaVersion)
		}

		r.converters[key] = c
	}

	return r, nil
}

// Start listens on the configured addresses and serves in the background.
func (r *Receiver) Start(ctx context.Context) error {
	if r.config.GRPCAddr != "" {
		lis, err := net.Listen("tcp", r.config.GRPCAddr)
		if err != nil {
			return fmt.Errorf("listen on OTLP gRPC address: %w", err)
		}

		r.grpcServer = grpc.NewServer(grpc.MaxRecvMsgSize(maxRequestBytes))
		collectorlogs.RegisterLogsServiceServer(r.grpcServer, r)
		collectormetrics.RegisterMetricsServiceServer(r.grpcServer, metricsService{r: r})

		go func() {
			if err := r.grpcServer.Serve(lis); err != nil {
				r.log.WithError(err).WithContext(ctx).Error("OTLP gRPC server stopped")
			}
		}()

		r.log.WithField("address", lis.Addr().String()).WithContext(ctx).Info("Receiving OTLP logs and metrics over gRPC")
	}

	if r.config.HTTPAddr != "" {
		lis, err := net.Listen("tcp", r.config.HTTPAddr)
		if err != nil {
			return fmt.Errorf("listen on OTLP HTTP address: %w", err)
		}

		mux := http.NewServeMux()
		mux.Handle(LogsPath, r)
		mux.HandleFunc(MetricsPath, func(w http.ResponseWriter, req *http.Request) {
			serveHTTP(w, req, &collectormetrics.ExportMetricsServiceRequest{}, r.exportMetrics)
		})

		r.httpServer = &http.Server{Handler: mux, ReadHeaderTimeout: 15 * time.Second}

		go func() {
			if err := r.httpServer.Serve(lis); err != nil && !errors.Is(err, http.ErrServerClosed) {
				r.log.WithError(err).WithContext(ctx).Error("OTLP HTTP server stopped")
			}
		}()

		r.log.WithField("address", lis.Addr().String()).WithContext(ctx).Info("Receiving OTLP logs and metrics over HTTP")
	}

	return nil
}

// Stop stops both servers, letting in-flight requests finish until ctx ends.
func (r *Receiver) Stop(ctx context.Context) error {
	if r.grpcServer != nil {
		stopped := make(chan struct{})

		go func() {
			r.grpcServer.GracefulStop()
			close(stopped)
		}()

		select {
		case <-stopped:
		case <-ctx.Done():
			r.grpcServer.Stop()
		}
	}

	if r.httpServer != nil {
		return r.httpServer.Shutdown(ctx)
	}

	return nil
}

// Export implements the OTLP LogsService.
func (r *Receiver) Export(ctx context.Context, req *collectorlogs.ExportLogsServiceRequest) (*collectorlogs.ExportLogsServiceResponse, error) {
	resp, err := r.export(ctx, req)
	if err != nil {
		return nil, status.Error(codes.Unavailable, err.Error())
	}

	return resp, nil
}

// ServeHTTP implements OTLP/HTTP protobuf logs.
func (r *Receiver) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	serveHTTP(w, req, &collectorlogs.ExportLogsServiceRequest{}, r.export)
}

func serveHTTP[Req, Resp proto.Message](w http.ResponseWriter, req *http.Request, exportReq Req, export func(context.Context, Req) (Resp, error)) {
	if req.Method != http.MethodPost {
		writeHTTPStatus(w, http.StatusMethodNotAllowed, codes.Unimplemented, "only POST is supported")

		return
	}

	if mediaType, _, err := mime.ParseMediaType(req.Header.Get("Content-Type")); err != nil || mediaType != protobufMediaType {
		writeHTTPStatus(w, http.StatusUnsupportedMediaType, codes.InvalidArgument, "only "+protobufMediaType+" is supported")

		return
	}

	body, err := readBody(w, req)
	if err != nil {
		writeHTTPStatus(w, http.StatusBadRequest, codes.InvalidArgument, err.Error())

		return
	}

	if err = proto.Unmarshal(body, exportReq); err != nil {
		writeHTTPStatus(w, http.StatusBadRequest, codes.InvalidArgument, "invalid "+string(exportReq.ProtoReflect().Descriptor().Name()))

		return
	}

	resp, err := export(req.Context(), exportReq)
	if err != nil {
		writeHTTPStatus(w, http.StatusServiceUnavailable, codes.Unavailable, err.Error())

		return
	}

	out, err := proto.Marshal(resp)
	if err != nil {
		writeHTTPStatus(w, http.StatusInternalServerError, codes.Internal, "failed to encode response")

		return
	}

	w.Header().Set("Content-Type", protobufMediaType)
	_, _ = w.Write(out)
}

type pendingRecord struct {
	resource  *resourcev1.Resource
	record    *logsv1.LogRecord
	converter Converter
}

func (r *Receiver) export(ctx context.Context, req *collectorlogs.ExportLogsServiceRequest) (*collectorlogs.ExportLogsServiceResponse, error) {
	var (
		pending     []pendingEvent
		unsupported int
	)

	for _, resourceLogs := range req.GetResourceLogs() {
		for _, scopeLogs := range resourceLogs.GetScopeLogs() {
			for _, record := range scopeLogs.GetLogRecords() {
				converter, ok := r.converters[converterKey{eventName: record.GetEventName(), schemaVersion: schemaVersion(record)}]
				if !ok {
					unsupported++

					r.log.WithField("event_name", record.GetEventName()).WithField("schema_version", schemaVersion(record)).WithContext(ctx).Debug("Discarded OTLP record without a converter")

					continue
				}

				p := pendingRecord{resource: resourceLogs.GetResource(), record: record, converter: converter}
				pending = append(pending, pendingEvent{label: converter.EventName, convert: func(meta *xatu.ClientMeta) (*xatu.DecoratedEvent, error) {
					return convert(p, meta)
				}})
			}
		}
	}

	r.metrics.addUnsupported(unsupported)

	rejected, message, err := r.admit(ctx, pending, r.metrics.addRecord)
	if err != nil {
		return nil, err
	}

	resp := &collectorlogs.ExportLogsServiceResponse{}
	if rejected > 0 {
		resp.PartialSuccess = &collectorlogs.ExportLogsPartialSuccess{RejectedLogRecords: rejected, ErrorMessage: message}
	}

	return resp, nil
}

type pendingEvent struct {
	label   string
	convert func(meta *xatu.ClientMeta) (*xatu.DecoratedEvent, error)
}

type requestAdmission struct {
	rejected           int64
	firstRejection     string
	retryable          bool
	mayHaveSideEffects bool
}

func (a *requestAdmission) reject(count int, message string) {
	if a.rejected == 0 {
		a.firstRejection = message
	}

	a.rejected += int64(count)
}

func (r *Receiver) admit(ctx context.Context, pending []pendingEvent, count func(label, result string)) (rejected int64, message string, err error) {
	if len(pending) == 0 {
		return 0, "", nil
	}

	meta, err := r.meta(ctx)
	if err == nil && meta == nil {
		err = errors.New("empty client metadata")
	}

	if err != nil {
		for _, p := range pending {
			count(p.label, resultUnavailable)
		}

		return 0, "", fmt.Errorf("client metadata is not available yet: %w", err)
	}

	var outcome requestAdmission

	for i, p := range pending {
		if ctx.Err() != nil {
			for _, remaining := range pending[i:] {
				count(remaining.label, resultCancelled)
			}

			outcome.reject(len(pending)-i, "request canceled before admission")
			outcome.retryable = true

			break
		}

		event, err := p.convert(meta)
		if errors.Is(err, ErrUnsupportedRecord) {
			r.metrics.addUnsupported(1)
			continue
		}
		if err != nil {
			count(p.label, resultRejected)
			outcome.reject(1, fmt.Sprintf("%s: %.256s", p.label, err))

			continue
		}

		recordAdmission(p.label, r.emit(ctx, event), &outcome, count)
	}

	if outcome.retryable && !outcome.mayHaveSideEffects {
		return 0, "", errors.New("output admission is temporarily unavailable")
	}

	if outcome.rejected > 0 {
		r.log.WithField("rejected", outcome.rejected).WithField("first_error", outcome.firstRejection).WithContext(ctx).Debug("Rejected OTLP telemetry")
	}

	return outcome.rejected, outcome.firstRejection, nil
}

func recordAdmission(label string, result Admission, outcome *requestAdmission, count func(label, result string)) {
	const rejectedMessage = "Sentry output admission failed"

	switch result {
	case AdmissionAdmitted:
		count(label, resultAdmitted)

		outcome.mayHaveSideEffects = true
	case AdmissionFiltered:
		count(label, resultFiltered)
	case AdmissionRejected, AdmissionUnavailable:
		count(label, resultAdmissionRejected)
		outcome.reject(1, rejectedMessage)
		outcome.retryable = outcome.retryable || result == AdmissionUnavailable
	case AdmissionIncomplete:
		count(label, resultAdmissionIncomplete)
		outcome.reject(1, rejectedMessage)
		outcome.mayHaveSideEffects = true
	default:
		count(label, resultAdmissionUnknown)

		outcome.mayHaveSideEffects = true
	}
}

func convert(p pendingRecord, meta *xatu.ClientMeta) (*xatu.DecoratedEvent, error) {
	record, err := newRecord(p.resource, p.record)
	if err != nil {
		return nil, err
	}

	event, err := newEvent(meta, record.Time)
	if err != nil {
		return nil, err
	}

	if err := p.converter.Convert(record, event); err != nil {
		return nil, err
	}

	return event, nil
}

func newEvent(meta *xatu.ClientMeta, at time.Time) (*xatu.DecoratedEvent, error) {
	clientMeta, ok := proto.Clone(meta).(*xatu.ClientMeta)
	if !ok {
		return nil, errors.New("failed to copy client metadata")
	}

	return &xatu.DecoratedEvent{
		Event: &xatu.Event{
			DateTime: timestamppb.New(at),
			Id:       uuid.New().String(),
		},
		Meta: &xatu.Meta{Client: clientMeta},
	}, nil
}

func readBody(w http.ResponseWriter, req *http.Request) ([]byte, error) {
	reader := io.Reader(http.MaxBytesReader(w, req.Body, maxRequestBytes))

	switch req.Header.Get("Content-Encoding") {
	case "", "identity":
	case "gzip":
		gz, err := gzip.NewReader(reader)
		if err != nil {
			return nil, fmt.Errorf("invalid gzip body: %w", err)
		}

		defer gz.Close()

		reader = io.LimitReader(gz, maxRequestBytes+1)
	default:
		return nil, fmt.Errorf("unsupported content encoding %q", req.Header.Get("Content-Encoding"))
	}

	body, err := io.ReadAll(reader)
	if err != nil {
		return nil, fmt.Errorf("failed to read body: %w", err)
	}

	if len(body) > maxRequestBytes {
		return nil, errors.New("request body is too large")
	}

	return body, nil
}

func writeHTTPStatus(w http.ResponseWriter, httpStatus int, code codes.Code, message string) {
	body, _ := proto.Marshal(status.New(code, message).Proto())

	w.Header().Set("Content-Type", protobufMediaType)
	w.WriteHeader(httpStatus)
	_, _ = w.Write(body)
}

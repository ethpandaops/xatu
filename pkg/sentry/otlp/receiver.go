// Package otlp receives client telemetry events as OTLP logs and turns each
// event into its own typed Xatu event through converters registered by event
// name and schema version.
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

	maxRequestBytes   = 16 << 20
	protobufMediaType = "application/x-protobuf"
)

// ErrUnsupportedRecord lets a converter identify a supported envelope carrying
// an unknown family contract version. It is counted separately from malformed data.
var ErrUnsupportedRecord = errors.New("unsupported family contract version")

// Converter turns telemetry events of one event name and schema version into
// typed Xatu events.
type Converter struct {
	EventName     string
	SchemaVersion string
	// Convert sets event.Event.Name and event.Data from record. An error
	// rejects the record, except ErrUnsupportedRecord which is counted and discarded.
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

// Receiver serves OTLP LogsService over gRPC and OTLP/HTTP protobuf logs.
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

		go func() {
			if err := r.grpcServer.Serve(lis); err != nil {
				r.log.WithError(err).WithContext(ctx).Error("OTLP gRPC server stopped")
			}
		}()

		r.log.WithField("address", lis.Addr().String()).WithContext(ctx).Info("Receiving OTLP logs over gRPC")
	}

	if r.config.HTTPAddr != "" {
		lis, err := net.Listen("tcp", r.config.HTTPAddr)
		if err != nil {
			return fmt.Errorf("listen on OTLP HTTP address: %w", err)
		}

		mux := http.NewServeMux()
		mux.Handle(LogsPath, r)

		r.httpServer = &http.Server{Handler: mux, ReadHeaderTimeout: 15 * time.Second}

		go func() {
			if err := r.httpServer.Serve(lis); err != nil && !errors.Is(err, http.ErrServerClosed) {
				r.log.WithError(err).WithContext(ctx).Error("OTLP HTTP server stopped")
			}
		}()

		r.log.WithField("address", lis.Addr().String()).WithContext(ctx).Info("Receiving OTLP logs over HTTP")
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

	exportReq := &collectorlogs.ExportLogsServiceRequest{}
	if err = proto.Unmarshal(body, exportReq); err != nil {
		writeHTTPStatus(w, http.StatusBadRequest, codes.InvalidArgument, "invalid ExportLogsServiceRequest")

		return
	}

	resp, err := r.export(req.Context(), exportReq)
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
		pending     []pendingRecord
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

				pending = append(pending, pendingRecord{resource: resourceLogs.GetResource(), record: record, converter: converter})
			}
		}
	}

	r.metrics.addUnsupported(unsupported)

	if len(pending) == 0 {
		return &collectorlogs.ExportLogsServiceResponse{}, nil
	}

	meta, err := r.meta(ctx)
	if err == nil && meta == nil {
		err = errors.New("empty client metadata")
	}

	if err != nil {
		for _, p := range pending {
			r.metrics.addRecord(p.converter.EventName, resultUnavailable)
		}

		return nil, fmt.Errorf("client metadata is not available yet: %w", err)
	}

	return r.admitRecords(ctx, pending, meta)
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

func (r *Receiver) admitRecords(ctx context.Context, pending []pendingRecord, meta *xatu.ClientMeta) (*collectorlogs.ExportLogsServiceResponse, error) {
	var outcome requestAdmission

	for i, p := range pending {
		if ctx.Err() != nil {
			for _, remaining := range pending[i:] {
				r.metrics.addRecord(remaining.converter.EventName, resultCancelled)
			}

			outcome.reject(len(pending)-i, "request canceled before record admission")
			outcome.retryable = true

			break
		}

		event, err := convert(p, meta)
		if errors.Is(err, ErrUnsupportedRecord) {
			r.metrics.addUnsupported(1)

			continue
		}

		if err != nil {
			r.metrics.addRecord(p.converter.EventName, resultRejected)
			outcome.reject(1, fmt.Sprintf("%s: %.256s", p.converter.EventName, err))

			continue
		}

		r.recordAdmission(p.converter.EventName, r.emit(ctx, event), &outcome)
	}

	if outcome.retryable && !outcome.mayHaveSideEffects {
		return nil, errors.New("output admission is temporarily unavailable")
	}

	resp := &collectorlogs.ExportLogsServiceResponse{}

	if outcome.rejected > 0 {
		r.log.WithField("rejected", outcome.rejected).WithField("first_error", outcome.firstRejection).WithContext(ctx).Debug("Rejected OTLP telemetry records")

		resp.PartialSuccess = &collectorlogs.ExportLogsPartialSuccess{
			RejectedLogRecords: outcome.rejected,
			ErrorMessage:       outcome.firstRejection,
		}
	}

	return resp, nil
}

func (r *Receiver) recordAdmission(eventName string, result Admission, outcome *requestAdmission) {
	const rejectedMessage = "Sentry output admission failed"

	switch result {
	case AdmissionAdmitted:
		r.metrics.addRecord(eventName, resultAdmitted)

		outcome.mayHaveSideEffects = true
	case AdmissionFiltered:
		r.metrics.addRecord(eventName, resultFiltered)
	case AdmissionRejected, AdmissionUnavailable:
		r.metrics.addRecord(eventName, resultAdmissionRejected)
		outcome.reject(1, rejectedMessage)
		outcome.retryable = outcome.retryable || result == AdmissionUnavailable
	case AdmissionIncomplete:
		r.metrics.addRecord(eventName, resultAdmissionIncomplete)
		outcome.reject(1, rejectedMessage)
		outcome.mayHaveSideEffects = true
	default:
		r.metrics.addRecord(eventName, resultAdmissionUnknown)

		outcome.mayHaveSideEffects = true
	}
}

func convert(p pendingRecord, meta *xatu.ClientMeta) (*xatu.DecoratedEvent, error) {
	record, err := newRecord(p.resource, p.record)
	if err != nil {
		return nil, err
	}

	clientMeta, ok := proto.Clone(meta).(*xatu.ClientMeta)
	if !ok {
		return nil, errors.New("failed to copy client metadata")
	}

	event := &xatu.DecoratedEvent{
		Event: &xatu.Event{
			DateTime: timestamppb.New(record.Time),
			Id:       uuid.New().String(),
		},
		Meta: &xatu.Meta{Client: clientMeta},
	}

	if err := p.converter.Convert(record, event); err != nil {
		return nil, err
	}

	return event, nil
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

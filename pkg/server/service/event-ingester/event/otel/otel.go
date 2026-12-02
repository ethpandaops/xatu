// Package otel lists the client telemetry event types that sentries receive
// over OTLP logs. A registered event <family>.<name> has the type
// OTEL_<FAMILY>_<NAME>.
package otel

// Types lists every OTLP telemetry event type.
var Types = []string{
	"OTEL_PQ_CONTEXT",
	"OTEL_PQ_AGGREGATE_RECEIVED",
	"OTEL_PQ_AGGREGATE_PROCESSED",
	"OTEL_PQ_AGGREGATE_PUBLISHED",
	"OTEL_PQ_VALIDATION_BATCH",
	"OTEL_PQ_OPERATION_ADMITTED",
	"OTEL_PQ_OPERATION_COMPLETED",
	"OTEL_PQ_DUTY_SCHEDULED",
	"OTEL_PQ_DUTY_COMPLETED",
	"OTEL_PQ_AGGREGATE_TRAFFIC",
	"OTEL_CL_CONTEXT",
	"OTEL_CL_OBJECT_PUBLISHED",
	"OTEL_CL_OBJECT_RECEIVED",
	"OTEL_CL_OBJECT_PROCESSED",
	"OTEL_CL_OBJECT_STAGE",
	"OTEL_CL_TRAFFIC_CONTEXT",
}

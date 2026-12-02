package otlp

import "github.com/prometheus/client_golang/prometheus"

const (
	resultAdmitted            = "admitted"
	resultAdmissionRejected   = "admission_rejected"
	resultAdmissionIncomplete = "admission_incomplete"
	resultAdmissionUnknown    = "admission_unknown"
	resultFiltered            = "filtered"
	resultUnsupported         = "unsupported"
	resultRejected            = "rejected"
	resultUnavailable         = "unavailable"
	resultCancelled           = "cancelled"
	resultNotAllowed          = "not_allowed"
)

// Metrics counts the receiver's OTLP log records and metric data points.
type Metrics struct {
	records *prometheus.CounterVec
	points  *prometheus.CounterVec
}

// NewMetrics registers the receiver metrics under namespace with registerer.
func NewMetrics(namespace string, registerer prometheus.Registerer) (*Metrics, error) {
	m := &Metrics{
		records: prometheus.NewCounterVec(prometheus.CounterOpts{
			Namespace: namespace,
			Name:      "otlp_log_records_total",
			Help: "Decoded OTLP log record attempts by event name and Sentry admission result. " +
				"Admitted means handed off to all applicable output queues, before export or storage.",
		}, []string{"event_name", "result"}),
		points: prometheus.NewCounterVec(prometheus.CounterOpts{
			Namespace: namespace,
			Name:      "otlp_metric_data_points_total",
			Help: "OTLP metric data point attempts by allowlisted metric name and Sentry admission result. " +
				"Data points of metrics outside the allowlist count as not_allowed with an empty metric name.",
		}, []string{"metric_name", "result"}),
	}

	for _, c := range []prometheus.Collector{m.records, m.points} {
		if err := registerer.Register(c); err != nil {
			return nil, err
		}
	}

	return m, nil
}

func (m *Metrics) addRecord(eventName, result string) {
	m.records.WithLabelValues(eventName, result).Inc()
}

func (m *Metrics) addUnsupported(count int) {
	if count > 0 {
		m.records.WithLabelValues(resultUnsupported, resultUnsupported).Add(float64(count))
	}
}

func (m *Metrics) addPoint(metricName, result string) {
	m.points.WithLabelValues(metricName, result).Inc()
}

func (m *Metrics) addNotAllowedPoints(count int) {
	if count > 0 {
		m.points.WithLabelValues("", resultNotAllowed).Add(float64(count))
	}
}

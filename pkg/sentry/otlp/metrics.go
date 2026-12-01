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
)

// Metrics counts the receiver's OTLP log records.
type Metrics struct {
	records *prometheus.CounterVec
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
	}

	if err := registerer.Register(m.records); err != nil {
		return nil, err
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

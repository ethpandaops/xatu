package otlp

import "github.com/prometheus/client_golang/prometheus"

const (
	resultAccepted    = "accepted"
	resultUnsupported = "unsupported"
	resultRejected    = "rejected"
	resultUnavailable = "unavailable"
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
			Help: "OTLP log records received, by event name and result: accepted (converted and sent), " +
				"unsupported (no converter for the event name and schema version, discarded, counted under event_name \"unsupported\"), " +
				"rejected (failed conversion) or unavailable (client metadata not ready, the client retries)",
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

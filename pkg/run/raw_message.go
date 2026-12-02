package run

import "gopkg.in/yaml.v3"

type RawMessage struct {
	node *yaml.Node
}

func (r *RawMessage) UnmarshalYAML(value *yaml.Node) error {
	r.node = value

	return nil
}

// Unmarshal decodes the captured block into v, leaving v untouched when there is no block.
func (r *RawMessage) Unmarshal(v any) error {
	if r == nil || r.node == nil {
		return nil
	}

	return r.node.Decode(v)
}

// Bytes returns the captured block as YAML, empty when there is no block.
func (r *RawMessage) Bytes() ([]byte, error) {
	if r == nil || r.node == nil {
		return []byte{}, nil
	}

	return yaml.Marshal(r.node)
}

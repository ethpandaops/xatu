package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"time"

	"github.com/OffchainLabs/prysm/v7/consensus-types/primitives"
	ethtypes "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/libp2p/go-libp2p/core/protocol"
	ma "github.com/multiformats/go-multiaddr"

	"github.com/ethpandaops/xatu/pkg/clmimicry"
)

type wireEvent struct {
	Type        string          `json:"Type"`
	Topic       string          `json:"Topic"`
	PeerID      string          `json:"PeerID"`
	Timestamp   time.Time       `json:"Timestamp"`
	PayloadType string          `json:"PayloadType"`
	Data        json.RawMessage `json:"Data"`
}

type sszPayload struct {
	clmimicry.TraceEventPayloadMetaData
	SSZ []byte `json:"SSZ"`
}

type connectionPayload struct {
	RemotePeer   string
	RemoteMaddrs string
	AgentVersion string
	Direction    string
	Opened       time.Time
	Limited      bool
}

type heartbeatPayload struct {
	RemotePeer      string
	RemoteMaddrs    string
	LatencyMs       int64
	AgentVersion    string
	Direction       uint32
	Protocols       []string
	ConnectionAgeNs int64
}

type identifyPayload = struct {
	RemotePeer      string
	Success         bool
	Error           string
	AgentVersion    string
	ProtocolVersion string
	Protocols       []string
	ListenAddrs     []string
	ObservedAddr    string
	Transport       string
	Security        string
	Muxer           string
	Direction       string
	RemoteMultiaddr string
}

func decodeEvent(line []byte) (*clmimicry.TraceEvent, error) {
	var w wireEvent
	if err := json.Unmarshal(line, &w); err != nil {
		return nil, err
	}

	var pid peer.ID

	if w.PeerID != "" {
		decoded, err := peer.Decode(w.PeerID)
		if err != nil {
			return nil, fmt.Errorf("peer id: %w", err)
		}

		pid = decoded
	}

	payload, err := decodePayload(w.PayloadType, w.Data)
	if err != nil {
		return nil, fmt.Errorf("decoding %s payload of %s: %w", w.PayloadType, w.Type, err)
	}

	return &clmimicry.TraceEvent{
		Type:      w.Type,
		Topic:     w.Topic,
		PeerID:    pid,
		Timestamp: w.Timestamp,
		Payload:   payload,
	}, nil
}

type sszMessage interface {
	UnmarshalSSZ(buf []byte) error
}

func decodeSSZ[T any, PT interface {
	*T
	sszMessage
}](data []byte) (*clmimicry.TraceEventPayloadMetaData, PT, error) {
	var p sszPayload
	if err := json.Unmarshal(data, &p); err != nil {
		return nil, nil, err
	}

	msg := PT(new(T))
	if err := msg.UnmarshalSSZ(p.SSZ); err != nil {
		return nil, nil, fmt.Errorf("ssz decode: %w", err)
	}

	return &p.TraceEventPayloadMetaData, msg, nil
}

func typed[T any](data []byte) (*T, error) {
	v := new(T)
	if err := json.Unmarshal(data, v); err != nil {
		return nil, err
	}

	return v, nil
}

//nolint:gocyclo // one case per Hermes payload type.
func decodePayload(payloadType string, data []byte) (any, error) {
	switch payloadType {
	case "":
		return nil, nil
	case "map":
		return decodeGoMap(data)
	case "RpcMeta":
		return typed[clmimicry.RpcMeta](data)
	case "Connection":
		c, err := typed[connectionPayload](data)
		if err != nil {
			return nil, err
		}

		addr, err := ma.NewMultiaddr(c.RemoteMaddrs)
		if err != nil {
			return nil, err
		}

		return struct {
			RemotePeer   string
			RemoteMaddrs ma.Multiaddr
			AgentVersion string
			Direction    string
			Opened       time.Time
			Limited      bool
		}{c.RemotePeer, addr, c.AgentVersion, c.Direction, c.Opened, c.Limited}, nil
	case "Heartbeat":
		h, err := typed[heartbeatPayload](data)
		if err != nil {
			return nil, err
		}

		addr, err := ma.NewMultiaddr(h.RemoteMaddrs)
		if err != nil {
			return nil, err
		}

		return struct {
			RemotePeer      string
			RemoteMaddrs    ma.Multiaddr
			LatencyMs       int64
			AgentVersion    string
			Direction       uint32
			Protocols       []string
			ConnectionAgeNs int64
		}{h.RemotePeer, addr, h.LatencyMs, h.AgentVersion, h.Direction, h.Protocols, h.ConnectionAgeNs}, nil
	case "Identify":
		v, err := typed[identifyPayload](data)
		if err != nil {
			return nil, err
		}

		return *v, nil
	case "Phase0Block":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlock](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewPhase0BlockPayload(msg, meta), nil
	case "AltairBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockAltair](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewAltairBlockPayload(msg, meta), nil
	case "BellatrixBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockBellatrix](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewBellatrixBlockPayload(msg, meta), nil
	case "CapellaBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockCapella](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewCapellaBlockPayload(msg, meta), nil
	case "DenebBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockDeneb](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewDenebBlockPayload(msg, meta), nil
	case "ElectraBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockElectra](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewElectraBlockPayload(msg, meta), nil
	case "FuluBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockFulu](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewFuluBlockPayload(msg, meta), nil
	case "GloasBlock":
		meta, msg, err := decodeSSZ[ethtypes.SignedBeaconBlockGloas](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewGloasBlockPayload(msg, meta), nil
	case "Attestation":
		meta, msg, err := decodeSSZ[ethtypes.Attestation](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewAttestationPayload(msg, meta), nil
	case "AttestationElectra":
		meta, msg, err := decodeSSZ[ethtypes.AttestationElectra](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewAttestationElectraPayload(msg, meta), nil
	case "SingleAttestation":
		meta, msg, err := decodeSSZ[ethtypes.SingleAttestation](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewSingleAttestationPayload(msg, meta), nil
	case "SignedAggregateAttestationAndProof":
		meta, msg, err := decodeSSZ[ethtypes.SignedAggregateAttestationAndProof](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewSignedAggregateAttestationAndProofPayload(msg, meta), nil
	case "SignedAggregateAttestationAndProofElectra":
		meta, msg, err := decodeSSZ[ethtypes.SignedAggregateAttestationAndProofElectra](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewSignedAggregateAttestationAndProofElectraPayload(msg, meta), nil
	case "SignedAggregateAttestationAndProofGloas":
		meta, msg, err := decodeSSZ[ethtypes.SignedAggregateAttestationAndProofGloas](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewSignedAggregateAttestationAndProofGloasPayload(msg, meta), nil
	case "BlobSidecar":
		meta, msg, err := decodeSSZ[ethtypes.BlobSidecar](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewBlobSidecarPayload(msg, meta), nil
	case "DataColumnSidecar":
		meta, msg, err := decodeSSZ[ethtypes.DataColumnSidecar](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewDataColumnSidecarPayload(msg, meta), nil
	case "DataColumnSidecarGloas":
		meta, msg, err := decodeSSZ[ethtypes.DataColumnSidecarGloas](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewDataColumnSidecarGloasPayload(msg, meta), nil
	case "ExecutionPayloadEnvelope":
		meta, msg, err := decodeSSZ[ethtypes.SignedExecutionPayloadEnvelope](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewExecutionPayloadEnvelopePayload(msg, meta), nil
	case "ExecutionPayloadBid":
		meta, msg, err := decodeSSZ[ethtypes.SignedExecutionPayloadBid](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewExecutionPayloadBidPayload(msg, meta), nil
	case "PayloadAttestationMessage":
		meta, msg, err := decodeSSZ[ethtypes.PayloadAttestationMessage](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewPayloadAttestationMessagePayload(msg, meta), nil
	case "ProposerPreferences":
		meta, msg, err := decodeSSZ[ethtypes.SignedProposerPreferences](data)
		if err != nil {
			return nil, err
		}

		return clmimicry.NewProposerPreferencesPayload(msg, meta), nil
	case "MessagePayload":
		return typed[clmimicry.TraceEventMessagePayload](data)
	case "PartialDataColumn":
		return typed[clmimicry.TraceEventPartialDataColumn](data)
	case "PartialDataColumnOutcome":
		return typed[clmimicry.TraceEventPartialDataColumnOutcome](data)
	case "DataColumnCompleted":
		return typed[clmimicry.TraceEventDataColumnCompleted](data)
	case "CustodyProbe":
		return typed[clmimicry.TraceEventCustodyProbe](data)
	case "EngineAPINewPayload":
		return typed[clmimicry.TraceEventConsensusEngineAPINewPayload](data)
	case "EngineAPIGetBlobs":
		return typed[clmimicry.TraceEventConsensusEngineAPIGetBlobs](data)
	case "BeaconSyntheticPayloadStatusResolved":
		return typed[clmimicry.TraceEventBeaconSyntheticPayloadStatusResolved](data)
	case "BeaconSyntheticBuilderPendingPaymentSettlement":
		return typed[clmimicry.TraceEventBeaconSyntheticBuilderPendingPaymentSettlement](data)
	case "BeaconSyntheticPayloadAttestationProcessed":
		return typed[clmimicry.TraceEventBeaconSyntheticPayloadAttestationProcessed](data)
	default:
		return typed[clmimicry.TraceEventPayloadMetaData](data)
	}
}

func decodeGoMap(data []byte) (map[string]any, error) {
	var raw map[string][2]json.RawMessage

	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()

	if err := dec.Decode(&raw); err != nil {
		return nil, err
	}

	if raw == nil {
		return map[string]any(nil), nil
	}

	out := make(map[string]any, len(raw))

	for key, entry := range raw {
		var kind string
		if err := json.Unmarshal(entry[0], &kind); err != nil {
			return nil, err
		}

		value, err := decodeGoValue(kind, entry[1])
		if err != nil {
			return nil, fmt.Errorf("%s: %w", key, err)
		}

		out[key] = value
	}

	return out, nil
}

func decodeGoValue(kind string, raw json.RawMessage) (any, error) {
	str := func() (string, error) {
		var s string
		err := json.Unmarshal(raw, &s)

		return s, err
	}
	num := func() (string, error) {
		var n json.Number

		dec := json.NewDecoder(bytes.NewReader(raw))
		dec.UseNumber()
		err := dec.Decode(&n)

		return n.String(), err
	}
	u64 := func() (uint64, error) {
		n, err := num()
		if err != nil {
			return 0, err
		}

		return strconv.ParseUint(n, 10, 64)
	}
	i64 := func() (int64, error) {
		n, err := num()
		if err != nil {
			return 0, err
		}

		return strconv.ParseInt(n, 10, 64)
	}

	switch kind {
	case "string":
		return str()
	case "peer.ID":
		s, err := str()
		if err != nil {
			return nil, err
		}

		return peer.Decode(s)
	case "protocol.ID":
		s, err := str()

		return protocol.ID(s), err
	case "int":
		v, err := i64()

		return int(v), err
	case "int64":
		return i64()
	case "uint64":
		return u64()
	case "uint32":
		v, err := u64()

		return uint32(v), err //nolint:gosec // bounded by the generator.
	case "float64":
		var f float64
		err := json.Unmarshal(raw, &f)

		return f, err
	case "bool":
		var b bool
		err := json.Unmarshal(raw, &b)

		return b, err
	case "nil":
		return nil, nil
	case "primitives.Slot":
		v, err := u64()

		return primitives.Slot(v), err
	case "primitives.Epoch":
		v, err := u64()

		return primitives.Epoch(v), err
	case "time.Time":
		var t time.Time
		err := json.Unmarshal(raw, &t)

		return t, err
	case "map":
		return decodeGoMap(raw)
	default:
		return nil, fmt.Errorf("unsupported go type %q", kind)
	}
}

type staticDuties struct {
	epochs map[phase0.Epoch][]committee
}

type committee struct {
	Slot       phase0.Slot
	Index      phase0.CommitteeIndex
	Validators []string
}

type rawCommittee struct {
	Slot       string   `json:"slot"`
	Index      string   `json:"index"`
	Validators []string `json:"validators"`
}

func loadDuties(path string, slotsPerEpoch uint64) (*staticDuties, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}

	var wrapped struct {
		Data []rawCommittee `json:"data"`
	}

	if err := json.Unmarshal(raw, &wrapped); err != nil {
		return nil, err
	}

	d := &staticDuties{epochs: make(map[phase0.Epoch][]committee)}

	for _, rc := range wrapped.Data {
		slot, err := strconv.ParseUint(rc.Slot, 10, 64)
		if err != nil {
			return nil, err
		}

		index, err := strconv.ParseUint(rc.Index, 10, 64)
		if err != nil {
			return nil, err
		}

		c := committee{Slot: phase0.Slot(slot), Index: phase0.CommitteeIndex(index), Validators: rc.Validators}
		epoch := phase0.Epoch(slot / slotsPerEpoch)
		d.epochs[epoch] = append(d.epochs[epoch], c)
	}

	return d, nil
}

func (d *staticDuties) GetValidatorIndex(epoch phase0.Epoch, slot phase0.Slot, committeeIndex phase0.CommitteeIndex, position uint64) (phase0.ValidatorIndex, error) {
	committees, ok := d.epochs[epoch]
	if !ok {
		return 0, fmt.Errorf("duties for epoch %d are not known", epoch)
	}

	for _, c := range committees {
		if c.Slot != slot || c.Index != committeeIndex {
			continue
		}

		if position < uint64(len(c.Validators)) {
			v, err := strconv.ParseUint(c.Validators[position], 10, 64)

			return phase0.ValidatorIndex(v), err
		}

		return 0, fmt.Errorf("position %d is out of range for slot %d in epoch %d in committee %d", position, slot, epoch, committeeIndex)
	}

	return 0, fmt.Errorf("validator index not found")
}

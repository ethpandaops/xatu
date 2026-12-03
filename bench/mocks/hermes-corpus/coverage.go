package main

import (
	"encoding/hex"
	"fmt"
	"time"

	"github.com/OffchainLabs/go-bitfield"
	eth "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
	"github.com/libp2p/go-libp2p/core/peer"

	"github.com/ethpandaops/xatu/pkg/clmimicry"
)

func u64p(v uint64) *uint64 { return &v }

func (g *generator) coverage(slot uint64) {
	start := time.Unix(mainnetGenesis+int64(slot)*12, 0)
	n := 0
	at := func() time.Time {
		n++

		return start.Add(time.Duration(n*7) * time.Millisecond)
	}
	shape := blockShape{slot: slot, proposer: 42, full: true, txs: 20, blobs: 3}
	bt := topic("beacon_block")

	g.gossip(at(), bt, "Phase0Block", g.b.phase0Block(shape))
	g.gossip(at(), bt, "AltairBlock", g.b.altairBlock(shape))
	g.gossip(at(), bt, "BellatrixBlock", g.b.bellatrixBlock(shape))
	g.gossip(at(), bt, "CapellaBlock", g.b.capellaBlock(shape))
	g.gossip(at(), bt, "DenebBlock", g.b.denebBlock(shape))
	g.gossip(at(), bt, "ElectraBlock", g.b.electraBlock(shape))
	g.gossip(at(), bt, "FuluBlock", g.b.fuluBlock(shape))
	g.gossip(at(), bt, "GloasBlock", g.b.gloasBlock(shape))
	shape.full = false
	g.gossip(at(), bt, "FuluBlock", g.b.fuluBlock(shape))
	g.gossip(at(), bt, "GloasBlock", g.b.gloasBlock(shape))

	head := g.b.bytes(32)
	committees := g.committees(slot)

	for i, set := range []struct {
		committee uint64
		bits      []uint64
	}{{3, []uint64{17}}, {5, []uint64{0}}, {7, []uint64{479}}, {9, []uint64{1, 2}}, {11, []uint64{}}} {
		bl := bitfield.NewBitlist(uint64(len(committees[set.committee])))
		for _, b := range set.bits {
			bl.SetBitAt(b, true)
		}

		att := &eth.Attestation{AggregationBits: bl, Data: g.b.attestationData(slot, set.committee, head), Signature: g.b.bytes(96)}
		g.gossip(at(), topic(fmt.Sprintf("beacon_attestation_%d", i)), "Attestation", att)
	}

	other := &eth.Attestation{AggregationBits: g.b.bitlist(64, 1), Data: g.b.attestationData(slot+40, 1, head), Signature: g.b.bytes(96)}
	g.gossip(at(), topic("beacon_attestation_9"), "Attestation", other)
	g.gossip(at(), topic("beacon_attestation_1"), "SingleAttestation", g.b.singleAttestation(slot, 12, 345, head))
	g.gossip(at(), topic("beacon_attestation_2"), "AttestationElectra", g.b.electraAttestations(slot+1, 1)[0])

	at2 := topic("beacon_aggregate_and_proof")
	g.gossip(at(), at2, "SignedAggregateAttestationAndProof", g.b.aggregatePhase0(slot, head))
	g.gossip(at(), at2, "SignedAggregateAttestationAndProofElectra", g.b.aggregateElectra(slot, head))
	g.gossip(at(), at2, "SignedAggregateAttestationAndProofGloas", g.b.aggregateGloas(slot, head))

	header := g.b.blockHeaderFor(slot, 42)
	g.gossip(at(), topic("blob_sidecar_1"), "BlobSidecar", g.b.blobSidecar(1, header))
	g.gossip(at(), topic("data_column_sidecar_5"), "DataColumnSidecar", g.b.dataColumnSidecar(5, header, 3))
	g.gossip(at(), topic("data_column_sidecar_6"), "DataColumnSidecarGloas", g.b.dataColumnSidecarGloas(6, slot, head, 3))
	g.gossip(at(), topic("data_column_sidecar_7"), "BlobSidecar", g.b.blobSidecar(2, header))

	g.gossip(at(), topic("execution_payload"), "ExecutionPayloadEnvelope", g.b.envelope(slot))
	g.gossip(at(), topic("execution_payload_bid"), "ExecutionPayloadBid", g.b.bid(slot, 4))
	g.gossip(at(), topic("payload_attestation_message"), "PayloadAttestationMessage", &eth.PayloadAttestationMessage{
		ValidatorIndex: 77, Data: g.b.payloadAttestationData(slot), Signature: g.b.bytes(96),
	})
	g.gossip(at(), topic("proposer_preferences"), "ProposerPreferences", g.b.proposerPreferences(slot+2))

	exit := &eth.VoluntaryExit{Epoch: 5, ValidatorIndex: 9}
	g.gossip(at(), topic("voluntary_exit"), "VoluntaryExit", exit)
	g.emit(at(), "HANDLE_MESSAGE", "", "", nil)
	g.emit(at(), "HANDLE_MESSAGE", "/eth2/short", "", nil)

	g.emit(at(), "GOSSIPSUB_MESSAGE_PAYLOAD", topic("beacon_block"), "MessagePayload", &clmimicry.TraceEventMessagePayload{
		TraceEventPayloadMetaData: g.meta(topic("beacon_block"), 512), Data: g.b.bytes(512), Outcome: clmimicry.MessagePayloadOutcomeDeliver,
	})
	g.emit(at(), "GOSSIPSUB_MESSAGE_PAYLOAD", "", "MessagePayload", &clmimicry.TraceEventMessagePayload{
		TraceEventPayloadMetaData: g.meta(topic("beacon_attestation_3"), 0), Outcome: clmimicry.MessagePayloadOutcomeReject, RejectReason: "bad",
	})

	for _, s := range []uint64{0, slot} {
		g.emit(at(), "GOSSIPSUB_PARTIAL_DATA_COLUMN", topic("data_column_sidecar_9"), "PartialDataColumn", &clmimicry.TraceEventPartialDataColumn{
			TraceEventPayloadMetaData: clmimicry.TraceEventPayloadMetaData{PeerID: g.peer(), MsgSize: 4096},
			Direction:                 clmimicry.PartialDirectionRecv, CapturePoint: clmimicry.PartialCapturePointWire, GroupID: hex.EncodeToString(g.b.bytes(8)),
			GroupVersion: 1, BlockRoot: "0x" + hex.EncodeToString(head), Slot: s, ColumnIndex: 9, HasMessage: true, CellsCount: 3,
			CellsBitmap: "0x0b", BitmapLength: 8, HasHeader: true, KZGCommitmentsCount: 6, ProposerIndex: 42, HasMetadata: true,
			MetadataSize: 12, MetadataAvailableCount: 2, MetadataRequestsCount: 1, MetadataAvailable: "0x03", MetadataRequests: "0x04",
		})
		g.emit(at(), "GOSSIPSUB_PARTIAL_DATA_COLUMN_OUTCOME", topic("data_column_sidecar_9"), "PartialDataColumnOutcome", &clmimicry.TraceEventPartialDataColumnOutcome{
			TraceEventPayloadMetaData: clmimicry.TraceEventPayloadMetaData{PeerID: g.peer(), Topic: topic("data_column_sidecar_10")},
			GroupID:                   "g1", BlockRoot: "0x01", Slot: s, ColumnIndex: 10, Stage: clmimicry.PartialOutcomeStageCells,
			Outcome: clmimicry.PartialOutcomeAccept, CellsCount: 4, NewCellsCount: 2,
		})
		g.emit(at(), "DATA_COLUMN_COMPLETED", topic("data_column_sidecar_11"), "DataColumnCompleted", &clmimicry.TraceEventDataColumnCompleted{
			TraceEventPayloadMetaData: clmimicry.TraceEventPayloadMetaData{PeerID: map[bool]string{true: "", false: g.peer()}[s == 0]},
			BlockRoot:                 "0x02", Slot: s, ColumnIndex: 11, CompletedVia: clmimicry.DataColumnCompletedViaEL,
			CellsTotal: 6, CellsFromGossip: 4, CellsFromEL: 2, ContributingPeers: 3, KZGCommitmentsCount: 6,
		})
	}

	g.emit(at(), "GOSSIPSUB_PARTIAL_DATA_COLUMN", topic("data_column_sidecar_9"), "MessagePayload", &clmimicry.TraceEventMessagePayload{})

	remote, _ := peer.Decode(g.peer())
	g.emit(at(), "CUSTODY_PROBE", "", "CustodyProbe", &clmimicry.TraceEventCustodyProbe{
		PeerID: &remote, Epoch: slot / 32, Slot: slot, BlockHash: "0xabc", Column: 17, Result: "success",
		Duration: 1500 * time.Millisecond, ColumnSize: 6,
	})
	g.emit(at(), "CUSTODY_PROBE", "", "CustodyProbe", &clmimicry.TraceEventCustodyProbe{Epoch: 3, Slot: 100, Error: "timeout", Result: "failure"})
	g.emit(at(), "CUSTODY_PROBE", "", "map", map[string]any{
		"JobStartTimestamp": tv("time.Time", start.UTC().Format(time.RFC3339Nano)),
		"PeerID":            tv("string", g.peer()),
		"Slot":              tv("uint64", slot),
		"Epoch":             tv("uint64", slot/32),
		"ColumnIndex":       tv("uint64", uint64(3)),
		"Result":            tv("string", "success"),
		"DurationMs":        tv("int64", int64(250)),
		"Error":             tv("string", ""),
		"BlockHash":         tv("string", "0xdef"),
		"ColumnSize":        tv("int", 4),
	})

	g.emit(at(), "CONSENSUS_ENGINE_API_NEWPAYLOAD", "", "EngineAPINewPayload", &clmimicry.TraceEventConsensusEngineAPINewPayload{
		RequestedAt: start, Duration: 35 * time.Millisecond, Slot: slot, BlockRoot: "0x01", ParentBlockRoot: "0x02", ProposerIndex: 42,
		BlockNumber: 21_000_000, BlockHash: "0x03", ParentHash: "0x04", GasUsed: 1, GasLimit: 2, TxCount: 3, BlobCount: 4,
		Status: "VALID", LatestValidHash: "0x03", MethodVersion: "V4", ExecutionClientVersion: "Geth/v1.16.4-stable-41714b49/linux-amd64/go1.24.7",
	})
	g.emit(at(), "CONSENSUS_ENGINE_API_GETBLOBS", "", "EngineAPIGetBlobs", &clmimicry.TraceEventConsensusEngineAPIGetBlobs{
		RequestedAt: start, Duration: 5 * time.Millisecond, Slot: slot, BlockRoot: "0x01", ParentBlockRoot: "0x02",
		RequestedCount: 2, VersionedHashes: []string{"0x01aa", "0x01bb"}, ReturnedCount: 1, Status: "PARTIAL",
		MethodVersion: "V2", ExecutionClientVersion: "reth/v1.8.2-9c30bf7/x86_64-unknown-linux-gnu",
	})

	g.emit(at(), "BEACON_SYNTHETIC_PAYLOAD_STATUS_RESOLVED", "", "BeaconSyntheticPayloadStatusResolved", &clmimicry.TraceEventBeaconSyntheticPayloadStatusResolved{
		ResolvedAt: start.Add(3 * time.Second), Slot: slot, BlockRoot: "0x01", BlockHash: "0x02", Status: 1, PreviousStatus: 0,
		PayloadTimelinessVotesPositive: 300, PayloadTimelinessVotesNegative: u64p(100), PayloadTimelinessVotesAbsent: u64p(112),
		DataAvailableVotesPositive: 400, PTCSize: 512,
	})
	g.emit(at(), "BEACON_SYNTHETIC_PAYLOAD_STATUS_RESOLVED", "", "BeaconSyntheticPayloadStatusResolved", &clmimicry.TraceEventBeaconSyntheticPayloadStatusResolved{
		ResolvedAt: start.Add(-3 * time.Second), Slot: slot, Status: 2, PreviousStatus: 1,
	})
	g.emit(at(), "BEACON_SYNTHETIC_BUILDER_PENDING_PAYMENT_SETTLEMENT", "", "BeaconSyntheticBuilderPendingPaymentSettlement", &clmimicry.TraceEventBeaconSyntheticBuilderPendingPaymentSettlement{
		ResolvedAt: start, Epoch: slot / 32, BuilderIndex: 3, FeeRecipient: "0xfee", Amount: 10, Weight: 20, Quorum: 30, Outcome: 1,
	})
	g.emit(at(), "BEACON_SYNTHETIC_PAYLOAD_ATTESTATION_PROCESSED", "", "BeaconSyntheticPayloadAttestationProcessed", &clmimicry.TraceEventBeaconSyntheticPayloadAttestationProcessed{
		ReceivedAt: start.Add(2 * time.Second), ProcessedAt: start.Add(2100 * time.Millisecond), Slot: slot, BeaconBlockRoot: "0x01",
		ValidatorIndex: 5, PayloadPresent: true, PeerID: g.peer(), ProcessingDurationMs: 100,
	})

	t := topic("beacon_attestation_4")
	g.emit(at(), "PUBLISH_MESSAGE", "", "map", map[string]any{"MsgID": tv("string", g.msgID()), "Topic": tv("string", t)})
	reject := g.messageMap(t)
	reject["Reason"] = tv("string", "validation ignored")
	g.emit(at(), "REJECT_MESSAGE", "", "map", reject)
	g.emit(at(), "REJECT_MESSAGE", "", "map", g.messageMap(t))
	noSeq := g.messageMap(t)
	noSeq["Seq"] = tv("string", "")
	g.emit(at(), "DELIVER_MESSAGE", "", "map", noSeq)
	badSize := g.messageMap(t)
	badSize["MsgSize"] = tv("int64", int64(5))
	g.emit(at(), "DUPLICATE_MESSAGE", "", "map", badSize)
	longSeq := g.messageMap(t)
	longSeq["Seq"] = tv("string", hex.EncodeToString(g.b.bytes(12)))
	g.emit(at(), "DUPLICATE_MESSAGE", "", "map", longSeq)
	g.emit(at(), "GRAFT", "", "map", map[string]any{"PeerID": tv("string", g.peer()), "Topic": tv("string", t)})
	g.emit(at(), "JOIN", "", "map", map[string]any{"Topic": tv("string", t)})
	g.emit(at(), "JOIN", "", "RpcMeta", g.rpcMeta())

	g.emit(at(), "HANDLE_METADATA", "", "map", map[string]any{
		"PeerID": tv("string", g.peer()), "AgentVersion": tv("string", "lodestar"), "Direction": tv("string", "outbound"),
		"Error": tv("string", "stream reset"), "LatencyS": tv("float64", 0.123456789),
	})
	g.emit(at(), "HANDLE_STATUS", "", "map", map[string]any{
		"PeerID": tv("peer.ID", g.peer()), "Request": tv("map", g.status(false)), "Error": tv("string", "bad status"),
	})
	g.emit(at(), "REQUEST_GOODBYE", "", "map", map[string]any{"Reason": tv("string", "no code")})
	g.emit(at(), "REQUEST_GOODBYE", "", "map", map[string]any{"Code": tv("uint64", uint64(1))})
	g.emit(at(), "THROTTLE_PEER", "", "map", map[string]any{"PeerID": tv("peer.ID", g.peer())})
	g.emit(at(), "CONNECTED", "", "map", map[string]any{})

	pid, _ := peer.Decode(g.peer())
	empty := &clmimicry.RpcMeta{PeerID: pid, Control: &clmimicry.RpcMetaControl{}}
	g.emit(at(), "RECV_RPC", "", "RpcMeta", empty)

	full := &clmimicry.RpcMeta{
		PeerID: pid,
		Messages: []clmimicry.RpcMetaMsg{
			{MsgID: g.msgID(), Topic: t}, {MsgID: "", Topic: t}, {MsgID: g.msgID(), Topic: ""},
		},
		Subscriptions: []clmimicry.RpcMetaSub{{Subscribe: true, TopicID: t}, {Subscribe: false, TopicID: ""}},
		Control: &clmimicry.RpcMetaControl{
			IHave:     []clmimicry.RpcControlIHave{{TopicID: t, MsgIDs: append(g.ids(30), "")}, {TopicID: "", MsgIDs: g.ids(3)}},
			IWant:     []clmimicry.RpcControlIWant{{MsgIDs: append(g.ids(40), "")}},
			Idontwant: []clmimicry.RpcControlIdontWant{{MsgIDs: g.ids(40)}},
			Graft:     []clmimicry.RpcControlGraft{{TopicID: t}, {TopicID: ""}},
			Prune:     []clmimicry.RpcControlPrune{{TopicID: t}, {TopicID: t, PeerIDs: []peer.ID{pid, pid}}},
		},
	}
	for _, typ := range []string{"RECV_RPC", "SEND_RPC", "DROP_RPC"} {
		g.emit(at(), typ, "", "RpcMeta", full)
	}

	g.emit(at(), "RECV_RPC", "", "map", map[string]any{})

	for range 40 {
		g.rpc(at())
	}

}

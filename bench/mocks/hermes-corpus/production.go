package main

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clmimicry"
)

var productionMix = mix{attestations: 690, aggregates: 200, columns: 128, blobs: 6, duplicates: 1780, misc: 60}

const (
	productionIHaveIDs      = 80
	productionDelivers      = 180
	productionPayloads      = 600
	productionPayloadReject = 10
	productionSendRPC       = 570
	productionRecvRPC       = 470
	productionRejects       = 370
)

func (g *generator) productionSlot(slot uint64) {
	g.slot(slot, productionMix)

	start := time.Unix(mainnetGenesis+int64(slot)*12, 0)
	at := func() time.Time { return start.Add(time.Duration(g.r.IntN(12000)) * time.Millisecond) }

	for range productionDelivers {
		g.deliver(at(), g.randomTopic())
	}

	for range productionSendRPC {
		g.emit(at(), "SEND_RPC", "", "RpcMeta", g.rpcMeta())
	}

	for range productionRecvRPC {
		g.emit(at(), "RECV_RPC", "", "RpcMeta", g.rpcMeta())
	}

	for range productionRejects {
		reject := g.messageMap(g.randomTopic())
		reject["Reason"] = tv("string", "validation ignored")
		g.emit(at(), "REJECT_MESSAGE", "", "map", reject)
	}

	for i := range productionPayloads {
		t := g.randomTopic()
		payload := &clmimicry.TraceEventMessagePayload{Outcome: clmimicry.MessagePayloadOutcomeDeliver}

		if i < productionPayloadReject {
			payload.Outcome, payload.RejectReason = clmimicry.MessagePayloadOutcomeReject, "validation failed"
		}

		payload.Data = g.b.bytes(200 + g.r.IntN(600))
		payload.TraceEventPayloadMetaData = g.meta(t, len(payload.Data))
		g.emit(at(), "GOSSIPSUB_MESSAGE_PAYLOAD", t, "MessagePayload", payload)
	}
}

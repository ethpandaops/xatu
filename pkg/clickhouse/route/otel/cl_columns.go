package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
)

func appendCLTime(t *cl.Time, at *chproto.ColDateTime64, mono *chproto.ColUInt64) {
	at.Append(route.TelemetryTime(t.GetUnixNs()))
	mono.Append(t.GetMonoNs().GetValue())
}

func appendCLPoint(p *cl.Point, at *chproto.ColNullable[time.Time], mono *chproto.ColNullable[uint64], missing *chproto.ColStr) {
	if t := p.GetTime(); t != nil {
		at.Append(chproto.NewNullable(route.TelemetryTime(t.GetUnixNs())))
		mono.Append(nullUInt(t.GetMonoNs()))
	} else {
		at.Append(chproto.Nullable[time.Time]{})
		mono.Append(chproto.Nullable[uint64]{})
	}

	missing.Append(p.GetMissing())
}

func appendCLMessage(m *cl.Message, topic, gossipID, missing *chproto.ColStr) {
	topic.Append(m.GetTopic())
	gossipID.Append(m.GetGossipId())
	missing.Append(m.GetMissing())
}

type clObjectColumns struct {
	missing            *chproto.ColStr
	slot               *chproto.ColNullable[uint64]
	beaconBlockRoot    *chproto.ColNullable[[]byte]
	proposerIndex      *chproto.ColNullable[uint64]
	builderIndex       *chproto.ColNullable[uint64]
	executionBlockHash *chproto.ColNullable[[]byte]
	signedEnvelopeRoot *chproto.ColNullable[[]byte]
}

func (c *clObjectColumns) append(o *cl.Object) {
	c.missing.Append(o.GetMissing())
	c.slot.Append(nullUInt(o.GetSlot()))
	c.beaconBlockRoot.Append(nullFixed(o.GetBeaconBlockRoot()))
	c.proposerIndex.Append(nullUInt(o.GetProposerIndex()))
	c.builderIndex.Append(nullUInt(o.GetBuilderIndex()))
	c.executionBlockHash.Append(nullFixed(o.GetExecutionBlockHash()))
	c.signedEnvelopeRoot.Append(nullFixed(o.GetSignedEnvelopeRoot()))
}

type clVoteColumns struct {
	forkDigest        *chproto.ColNullable[[]byte]
	signedVoteRoot    *chproto.ColNullable[[]byte]
	validatorIndex    *chproto.ColNullable[uint64]
	payloadPresent    *chproto.ColNullable[bool]
	blobDataAvailable *chproto.ColNullable[bool]
	committeeIndex    *chproto.ColNullable[uint64]
	attesterIndex     *chproto.ColNullable[uint64]
}

func (c *clVoteColumns) append(o *cl.Object) {
	c.forkDigest.Append(nullFixed(o.GetForkDigest()))
	c.signedVoteRoot.Append(nullFixed(o.GetSignedVoteRoot()))
	c.validatorIndex.Append(nullUInt(o.GetValidatorIndex()))

	if present := o.GetPayloadPresent(); present != nil {
		c.payloadPresent.Append(chproto.NewNullable(present.GetValue()))
	} else {
		c.payloadPresent.Append(chproto.Nullable[bool]{})
	}

	if available := o.GetBlobDataAvailable(); available != nil {
		c.blobDataAvailable.Append(chproto.NewNullable(available.GetValue()))
	} else {
		c.blobDataAvailable.Append(chproto.Nullable[bool]{})
	}

	c.committeeIndex.Append(nullUInt(o.GetCommitteeIndex()))
	c.attesterIndex.Append(nullUInt(o.GetAttesterIndex()))
}

type clCoverageColumns struct {
	hooks                [8][2]*chproto.ColStr
	afterDecompression   *chproto.ColStr
	afterDeduplication   *chproto.ColStr
	afterValidationQueue *chproto.ColStr
	receiveSources       *chproto.ColArr[string]
	publicationRoles     *chproto.ColArr[string]
}

func (c *clCoverageColumns) append(coverage *cl.Coverage) {
	hooks := []*cl.Hook{
		coverage.GetHandoff(), coverage.GetNetworkResult(), coverage.GetReceipt(), coverage.GetDecode(),
		coverage.GetValidation(), coverage.GetImportHook(), coverage.GetPayloadAvailable(), coverage.GetExecutionValidation(),
	}

	for i, h := range hooks {
		c.hooks[i][0].Append(h.GetStatus())
		c.hooks[i][1].Append(h.GetDescription())
	}

	c.afterDecompression.Append(coverage.GetReceiptAfterDecompression())
	c.afterDeduplication.Append(coverage.GetReceiptAfterDeduplication())
	c.afterValidationQueue.Append(coverage.GetReceiptAfterValidationQueue())
	c.receiveSources.Append(append([]string{}, coverage.GetReceiveSources()...))
	c.publicationRoles.Append(append([]string{}, coverage.GetPublicationRoles()...))
}

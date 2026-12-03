package sentry

import (
	"context"
	"fmt"

	eth2client "github.com/ethpandaops/go-eth2-client"
	"github.com/ethpandaops/go-eth2-client/api"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
)

// produceBlockV4 requests an ePBS proposal, which replaces the v3 proposal from
// Gloas on. It asks for a local build: no builders, and a zero boost factor so a
// p2p bid only wins when the local payload is unviable. The payload is requested
// with the block, so the proposal carries the envelope when the beacon node built
// it.
func (s *Sentry) produceBlockV4(ctx context.Context, slot phase0.Slot) (*api.VersionedEPBSProposal, error) {
	provider, ok := s.beacon.Node().Service().(eth2client.EPBSProposalProvider)
	if !ok {
		return nil, fmt.Errorf("unexpected service client type, expected: eth2client.EPBSProposalProvider, got %T", s.beacon.Node().Service())
	}

	includePayload := true

	rsp, err := provider.EPBSProposal(ctx, &api.EPBSProposalOpts{
		Slot:                   slot,
		RandaoReveal:           infinityRandaoReveal,
		SkipRandaoVerification: true,
		BuilderConfig: &gloas.BuilderConfig{
			Builders: []*gloas.BuilderEntry{},
		},
		IncludePayload: &includePayload,
	})
	if err != nil {
		return nil, fmt.Errorf("failed to request beacon block proposal v4: %w", err)
	}

	if rsp == nil || rsp.Data == nil || rsp.Data.IsEmpty() {
		return nil, fmt.Errorf("beacon block proposal v4 has no block")
	}

	return rsp.Data, nil
}

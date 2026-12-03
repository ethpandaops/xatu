use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use crate::{
    beacon::Block,
    events::Ctx,
    util::{hex0x, u64v},
};

pub(super) fn graffiti_events(ctx: &Ctx, block: &Block) -> Vec<DecoratedEvent> {
    let b = &block.block;
    let id = || ctx.block_identifier(block);
    vec![ctx.event(
        Name::BeaconApiEthV2BeaconBlockGraffiti,
        D::EthV2BeaconBlockGraffiti(x::BeaconBlockGraffitiData {
            proposer_index: u64v(b.message().proposer_index()),
            graffiti: hex0x(&b.message().body().graffiti().0),
        }),
        AD::EthV2BeaconBlockGraffiti(cm::AdditionalEthV2BeaconBlockGraffitiData { block: Some(id()) }),
    )]
}

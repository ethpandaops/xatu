use anyhow::{Context, Result};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::{Deriver, Kind};
use crate::{
    beacon::Block,
    convert::{execution_requests, gloas_execution_requests},
    events::Ctx,
    util::u64v,
};

impl Deriver {
    pub(super) async fn execution_requests(
        &self,
        ctx: &Ctx,
        block: &Block,
        slot: u64,
    ) -> Result<Vec<DecoratedEvent>> {
        let requests = if block.block.fork_name_unchecked().gloas_enabled() {
            let what = match self.kind {
                Kind::ExecutionRequestDeposit => "failed to get execution request deposits",
                Kind::ExecutionRequestWithdrawal => "failed to get execution request withdrawals",
                _ => "failed to get consolidations",
            };
            match self.envelope(slot).await.context(what)? {
                Some(e) => gloas_execution_requests(&e.message.execution_requests),
                None => return Ok(Vec::new()),
            }
        } else {
            match block.block.message().body().execution_requests() {
                Ok(r) => execution_requests(r),
                Err(_) => return Ok(Vec::new()),
            }
        };
        let id = ctx.block_identifier(block);
        Ok(match self.kind {
            Kind::ExecutionRequestDeposit => requests
                .deposits
                .into_iter()
                .enumerate()
                .map(|(i, d)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestDeposit,
                        D::EthV2BeaconBlockExecutionRequestDeposit(d),
                        AD::EthV2BeaconBlockExecutionRequestDeposit(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestDepositData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
            Kind::ExecutionRequestWithdrawal => requests
                .withdrawals
                .into_iter()
                .enumerate()
                .map(|(i, w)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal,
                        D::EthV2BeaconBlockExecutionRequestWithdrawal(w),
                        AD::EthV2BeaconBlockExecutionRequestWithdrawal(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestWithdrawalData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
            _ => requests
                .consolidations
                .into_iter()
                .enumerate()
                .map(|(i, c)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation,
                        D::EthV2BeaconBlockExecutionRequestConsolidation(c),
                        AD::EthV2BeaconBlockExecutionRequestConsolidation(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestConsolidationData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
        })
    }
}

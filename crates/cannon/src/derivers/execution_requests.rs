use anyhow::{Context, Result};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1::ElectraExecutionRequests,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::Block,
    convert::{execution_requests, gloas_execution_requests},
    util::u64v,
};

impl Deriver {
    async fn execution_requests(
        &self,
        block: &Block,
        slot: u64,
        what: &'static str,
    ) -> Result<Option<ElectraExecutionRequests>> {
        if block.block.fork_name_unchecked().gloas_enabled() {
            Ok(self
                .envelope(slot)
                .await
                .context(what)?
                .map(|e| gloas_execution_requests(&e.message.execution_requests)))
        } else {
            Ok(block
                .block
                .message()
                .body()
                .execution_requests()
                .ok()
                .map(execution_requests))
        }
    }

    pub(super) async fn execution_request_deposits(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<Vec<DecoratedEvent>> {
        let Some(requests) = self
            .execution_requests(block, slot, "failed to get execution request deposits")
            .await?
        else {
            return Ok(Vec::new());
        };
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        Ok(requests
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
            .collect())
    }

    pub(super) async fn execution_request_withdrawals(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<Vec<DecoratedEvent>> {
        let Some(requests) = self
            .execution_requests(block, slot, "failed to get execution request withdrawals")
            .await?
        else {
            return Ok(Vec::new());
        };
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        Ok(requests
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
            .collect())
    }

    pub(super) async fn execution_request_consolidations(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<Vec<DecoratedEvent>> {
        let Some(requests) = self
            .execution_requests(block, slot, "failed to get consolidations")
            .await?
        else {
            return Ok(Vec::new());
        };
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        Ok(requests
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
            .collect())
    }
}

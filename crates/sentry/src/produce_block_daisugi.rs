use anyhow::{Result, anyhow, bail};
use bls::SignatureBytes;
use eth2::{
    mixin::RequestAccept,
    types::{Accept, SkipRandaoVerification},
};
use reqwest::header::HeaderMap;
use ssz::Decode;
use types::{Graffiti, Slot};
use xatu_common::daisugi::{self, BlockContentsDaisugi};

use crate::{
    beacon::{BeaconNode, Spec, lh},
    block::{self, BlockData},
    produce_block_v4::low_u64,
};

pub(crate) struct Proposal {
    pub(crate) data: BlockData,
    pub(crate) execution_value: u64,
    pub(crate) consensus_value: u64,
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

fn value(headers: &HeaderMap, name: &str) -> Result<u64> {
    let raw = header(headers, name);
    low_u64(raw).ok_or_else(|| anyhow!("invalid {name} {raw:?}"))
}

pub(crate) async fn produce(
    beacon: &BeaconNode,
    slot: u64,
    randao_reveal: &SignatureBytes,
) -> Result<Proposal> {
    let path = beacon
        .client
        .get_validator_blocks_v3_path(
            Slot::new(slot),
            randao_reveal,
            Some(&Graffiti::default()),
            SkipRandaoVerification::Yes,
            Some(0),
            None,
        )
        .await
        .map_err(lh)?;
    let rsp = beacon
        .client
        .get_response(path, |b| b.accept(Accept::Ssz))
        .await
        .map_err(lh)?;
    let headers = rsp.headers().clone();
    let version = header(&headers, "Eth-Consensus-Version");
    if !version.eq_ignore_ascii_case(daisugi::VERSION) {
        bail!("unsupported daisugi block proposal version {version:?}");
    }
    if header(&headers, "Eth-Execution-Payload-Blinded").eq_ignore_ascii_case("true") {
        bail!("unexpected blinded proposal");
    }
    let bytes = rsp.bytes().await?;
    let contents = BlockContentsDaisugi::<Spec>::from_ssz_bytes(&bytes)
        .map_err(|e| anyhow!("failed to decode daisugi block contents: {e:?}"))?;
    Ok(Proposal {
        data: block::convert_daisugi_proposal(contents.block)?,
        execution_value: value(&headers, "Eth-Execution-Payload-Value")?,
        consensus_value: value(&headers, "Eth-Consensus-Block-Value")?,
    })
}

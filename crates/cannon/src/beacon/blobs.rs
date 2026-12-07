use eth2::{
    BeaconNodeHttpClient,
    mixin::RequestAccept,
    types::{Accept, GenericResponse},
};
use types::EthSpec;
use xatu_ethereum::beacon::{self as eth_beacon, is_status};

use super::{BeaconNode, E};

impl BeaconNode {
    pub(crate) async fn blobs(&self, block_id: &str) -> Result<Vec<Vec<u8>>, eth2::Error> {
        fetch_blobs(&self.client, block_id).await
    }
}

pub(super) async fn fetch_blobs(
    client: &BeaconNodeHttpClient,
    block_id: &str,
) -> Result<Vec<Vec<u8>>, eth2::Error> {
    let url = eth_beacon::endpoint(client, &["eth", "v1", "beacon", "blobs", block_id])
        .ok_or_else(|| eth2::Error::InvalidUrl(client.server().clone()))?;
    let response = match client.get_response(url.clone(), |b| b.accept(Accept::Ssz)).await {
        Err(e) if is_status(&e, &[400, 406, 415, 500]) => {
            client.get_response(url, |b| b.accept(Accept::Json)).await?
        }
        other => other?,
    };
    let ssz = eth_beacon::is_ssz(&response);
    let bytes = response.bytes().await?;
    if ssz {
        let size = E::bytes_per_blob();
        if bytes.len() % size != 0 {
            return Err(eth2::Error::InvalidSsz(ssz::DecodeError::InvalidByteLength {
                len: bytes.len(),
                expected: bytes.len() / size * size + size,
            }));
        }
        return Ok(bytes.chunks(size).map(<[u8]>::to_vec).collect());
    }
    let blobs: GenericResponse<Vec<String>> =
        serde_json::from_slice(&bytes).map_err(eth2::Error::InvalidJson)?;
    blobs
        .data
        .iter()
        .map(|b| {
            alloy_primitives::hex::decode(b)
                .map_err(|e| eth2::Error::InvalidSsz(ssz::DecodeError::BytesInvalid(e.to_string())))
        })
        .collect()
}

use std::io::{self, Read, Write};

use futures::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use libp2p::{StreamProtocol, request_response::Codec};

pub(crate) const STATUS_V1: &str = "/eth2/beacon_chain/req/status/1/ssz_snappy";
pub(crate) const STATUS_V2: &str = "/eth2/beacon_chain/req/status/2/ssz_snappy";
pub(crate) const METADATA_V2: &str = "/eth2/beacon_chain/req/metadata/2/ssz_snappy";
pub(crate) const METADATA_V3: &str = "/eth2/beacon_chain/req/metadata/3/ssz_snappy";
pub(crate) const PING_V1: &str = "/eth2/beacon_chain/req/ping/1/ssz_snappy";
pub(crate) const GOODBYE_V1: &str = "/eth2/beacon_chain/req/goodbye/1/ssz_snappy";

const MAX_CHUNK: usize = 1 << 20;
const STATUS_V1_LEN: usize = 84;
const METADATA_V2_LEN: usize = 17;

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn has_request_body(protocol: &str) -> bool {
    protocol != METADATA_V2 && protocol != METADATA_V3
}

async fn read_varint<T: AsyncRead + Unpin + Send>(io: &mut T) -> io::Result<usize> {
    let mut value: u64 = 0;
    for shift in (0..64).step_by(7) {
        let mut b = [0u8; 1];
        io.read_exact(&mut b).await?;
        value |= u64::from(b[0] & 0x7f) << shift;
        if b[0] & 0x80 == 0 {
            return usize::try_from(value).map_err(|_| invalid("varint overflow"));
        }
    }
    Err(invalid("varint overflow"))
}

fn varint(mut v: usize, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

// Peers may keep their write side open, so frames are read until `len` decompressed bytes are available.
async fn read_snappy<T: AsyncRead + Unpin + Send>(io: &mut T, len: usize) -> io::Result<Vec<u8>> {
    if len > MAX_CHUNK {
        return Err(invalid("chunk too large"));
    }
    let mut raw = Vec::new();
    let mut decoded = 0usize;
    while decoded < len {
        let mut header = [0u8; 4];
        io.read_exact(&mut header).await?;
        let size = usize::from(header[1]) | usize::from(header[2]) << 8 | usize::from(header[3]) << 16;
        if raw.len() + size > MAX_CHUNK * 2 {
            return Err(invalid("snappy stream too large"));
        }
        let start = raw.len() + 4;
        raw.extend_from_slice(&header);
        raw.resize(start + size, 0);
        io.read_exact(&mut raw[start..]).await?;
        let body = &raw[start..];
        match header[0] {
            0x00 if size >= 4 => {
                decoded += snap::raw::decompress_len(&body[4..]).map_err(|e| invalid(e.to_string()))?;
            }
            0x01 if size >= 4 => decoded += size - 4,
            0x00 | 0x01 => return Err(invalid("short snappy chunk")),
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(len);
    snap::read::FrameDecoder::new(&raw[..])
        .read_to_end(&mut out)
        .map_err(|e| invalid(e.to_string()))?;
    if out.len() != len {
        return Err(invalid("snappy length mismatch"));
    }
    Ok(out)
}

fn encode_chunk(payload: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    varint(payload.len(), out);
    let mut enc = snap::write::FrameEncoder::new(Vec::new());
    enc.write_all(payload)?;
    out.extend_from_slice(&enc.into_inner().map_err(|e| invalid(e.to_string()))?);
    Ok(())
}

#[derive(Clone, Default)]
pub(crate) struct SszSnappy;

impl Codec for SszSnappy {
    type Protocol = StreamProtocol;
    type Request = Vec<u8>;
    type Response = (StreamProtocol, Vec<u8>);

    async fn read_request<T>(&mut self, protocol: &StreamProtocol, io: &mut T) -> io::Result<Vec<u8>>
    where
        T: AsyncRead + Unpin + Send,
    {
        if !has_request_body(protocol.as_ref()) {
            return Ok(Vec::new());
        }
        let len = read_varint(io).await?;
        read_snappy(io, len).await
    }

    async fn read_response<T>(
        &mut self,
        protocol: &StreamProtocol,
        io: &mut T,
    ) -> io::Result<(StreamProtocol, Vec<u8>)>
    where
        T: AsyncRead + Unpin + Send,
    {
        let mut code = [0u8; 1];
        io.read_exact(&mut code).await?;
        let len = read_varint(io).await?;
        let payload = read_snappy(io, len).await?;
        if code[0] != 0 {
            return Err(invalid(format!(
                "error response {}: {}",
                code[0],
                String::from_utf8_lossy(&payload)
            )));
        }
        Ok((protocol.clone(), payload))
    }

    async fn write_request<T>(
        &mut self,
        protocol: &StreamProtocol,
        io: &mut T,
        req: Vec<u8>,
    ) -> io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        if !has_request_body(protocol.as_ref()) {
            return io.close().await;
        }
        let mut payload = req;
        if protocol.as_ref() == STATUS_V2 && payload.len() == STATUS_V1_LEN {
            payload.extend_from_slice(&0u64.to_le_bytes());
        }
        let mut out = Vec::new();
        encode_chunk(&payload, &mut out)?;
        io.write_all(&out).await?;
        io.close().await
    }

    async fn write_response<T>(
        &mut self,
        protocol: &StreamProtocol,
        io: &mut T,
        (_, mut payload): (StreamProtocol, Vec<u8>),
    ) -> io::Result<()>
    where
        T: AsyncWrite + Unpin + Send,
    {
        match protocol.as_ref() {
            STATUS_V1 => payload.truncate(STATUS_V1_LEN),
            STATUS_V2 if payload.len() == STATUS_V1_LEN => payload.extend_from_slice(&0u64.to_le_bytes()),
            METADATA_V2 => payload.truncate(METADATA_V2_LEN),
            METADATA_V3 if payload.len() == METADATA_V2_LEN => payload.extend_from_slice(&0u64.to_le_bytes()),
            _ => {}
        }
        let mut out = vec![0u8];
        encode_chunk(&payload, &mut out)?;
        io.write_all(&out).await?;
        io.close().await
    }
}

#[cfg(test)]
mod tests {
    use futures::io::Cursor;

    use super::*;

    #[tokio::test]
    async fn status_round_trips_through_ssz_snappy() {
        let status: Vec<u8> = (0..84u8).collect();
        let mut wire = Vec::new();
        let proto = StreamProtocol::new(STATUS_V2);
        SszSnappy
            .write_request(&proto, &mut Cursor::new(&mut wire), status.clone())
            .await
            .unwrap();
        let req = SszSnappy
            .read_request(&proto, &mut Cursor::new(wire))
            .await
            .unwrap();
        assert_eq!(req.len(), 92);
        assert_eq!(&req[..84], &status[..]);

        let mut wire = Vec::new();
        SszSnappy
            .write_response(&proto, &mut Cursor::new(&mut wire), (proto.clone(), req.clone()))
            .await
            .unwrap();
        wire.extend_from_slice(b"trailing bytes are not read");
        let (p, rsp) = SszSnappy
            .read_response(&proto, &mut Cursor::new(wire))
            .await
            .unwrap();
        assert_eq!(p, proto);
        assert_eq!(rsp, req);
    }
}

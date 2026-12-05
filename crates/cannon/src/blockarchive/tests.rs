use std::{
    fmt::Write as _,
    io::Write,
    sync::atomic::{AtomicUsize, Ordering},
};

use axum::{
    Router,
    extract::{Path, State as AxumState},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use bls::Signature;
use ssz::Encode;
use types::{
    BeaconBlock, ExecutionBlockHash, ExecutionPayloadEnvelope, ForkName, Hash256, SignedBeaconBlock,
    SignedExecutionPayloadEnvelope,
};

use super::*;
use crate::beacon::{E, block_root};

const SLOTS_PER_ERA: u64 = 64;

struct TestBlock {
    slot: u64,
    root: Hash256,
    ssz: Vec<u8>,
    envelope: Option<Vec<u8>>,
}

#[tokio::test]
async fn a_flight_nobody_awaited_is_not_reused() {
    let group = Arc::new(Group::new());
    let (done, finished) = tokio::sync::oneshot::channel();
    drop(group.run("era", 0, || async move {
        let _ = done.send(());
        1
    }));
    finished.await.unwrap();

    let next = group.run("era", 0, || async { 2 });

    assert_eq!(next.await, 2);
    assert!(group.inflight.lock().unwrap().is_empty());
}

fn signature(slot: u64) -> Signature {
    let mut bytes = [0u8; 96];
    bytes[0] = 0xc0;
    bytes[1..9].copy_from_slice(&slot.to_le_bytes());
    Signature::deserialize(&bytes).unwrap()
}

fn payload_hash(slot: u64) -> ExecutionBlockHash {
    ExecutionBlockHash::from_root(Hash256::left_padding_from(&(0xee00 + slot).to_be_bytes()))
}

/// A chain of blocks at `slots` of `spec`'s genesis fork; from Gloas, the payloads of `withheld`
/// slots are withheld and the others applied.
fn chain(spec: &ChainSpec, slots: &[u64], withheld: &[u64]) -> Vec<TestBlock> {
    let mut parent = Hash256::repeat_byte(1);
    let mut head = ExecutionBlockHash::from_root(Hash256::repeat_byte(0xaa));
    slots
        .iter()
        .map(|&slot| {
            let mut message = BeaconBlock::<E>::empty(spec);
            *message.slot_mut() = types::Slot::new(slot);
            *message.parent_root_mut() = parent;
            let applied = !withheld.contains(&slot);
            if let Ok(body) = message.body_gloas_mut() {
                let bid = &mut body.signed_execution_payload_bid.message;
                bid.parent_block_hash = head;
                bid.block_hash = payload_hash(slot);
                if applied {
                    head = payload_hash(slot);
                }
            }
            let mut block = SignedBeaconBlock::from_block(message, signature(slot));
            let gloas = block.fork_name_unchecked().gloas_enabled();
            let root = block_root(&mut block);
            parent = root;
            let envelope = (gloas && applied).then(|| {
                let mut message = ExecutionPayloadEnvelope::<E>::empty();
                message.payload.block_hash = payload_hash(slot);
                message.beacon_block_root = root;
                SignedExecutionPayloadEnvelope {
                    message,
                    signature: Signature::empty(),
                }
                .as_ssz_bytes()
            });
            TestBlock {
                slot,
                root,
                ssz: block.as_ssz_bytes(),
                envelope,
            }
        })
        .collect()
}

fn snappy(data: &[u8]) -> Vec<u8> {
    let mut w = snap::write::FrameEncoder::new(Vec::new());
    w.write_all(data).unwrap();
    w.into_inner().unwrap()
}

fn entry(typ: u16, data: &[u8]) -> Vec<u8> {
    let mut out = typ.to_le_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(data);
    out
}

fn slot_index(start: u64, offsets: &[i64]) -> Vec<u8> {
    let mut data = start.to_le_bytes().to_vec();
    for o in offsets {
        data.extend_from_slice(&o.to_le_bytes());
    }
    data.extend_from_slice(&(offsets.len() as u64).to_le_bytes());
    entry(0x3269, &data)
}

/// An e2store file of `entries` by slot of era 1, followed by its slot index and, for an era file,
/// a state entry and its index.
fn e2s(entries: &[(u64, u16, Vec<u8>)], era_file: bool) -> Vec<u8> {
    let mut file = entry(0x3265, &[]);
    let mut positions = HashMap::new();
    for (slot, typ, data) in entries {
        positions.insert(*slot, file.len() as i64);
        file.extend(entry(*typ, &snappy(data)));
    }
    let state = file.len() as i64;
    if era_file {
        file.extend(entry(0x0002, &snappy(b"state")));
    }
    let index = file.len() as i64;
    let offsets: Vec<i64> = (0..SLOTS_PER_ERA)
        .map(|s| positions.get(&s).map_or(0, |p| p - index))
        .collect();
    file.extend(slot_index(0, &offsets));
    if era_file {
        let state_index = file.len() as i64;
        file.extend(slot_index(SLOTS_PER_ERA, &[state - state_index]));
    }
    file
}

struct Server {
    url: String,
    requests: Arc<AtomicUsize>,
}

async fn serve(files: HashMap<String, Vec<u8>>) -> Server {
    type Files = Arc<HashMap<String, Vec<u8>>>;
    async fn listing(AxumState((files, requests)): AxumState<(Files, Arc<AtomicUsize>)>) -> String {
        requests.fetch_add(1, Ordering::Relaxed);
        files.keys().fold(String::new(), |mut out, f| {
            let _ = write!(out, r#"<a href="{f}">{f}</a>"#);
            out
        })
    }
    async fn file(
        AxumState((files, requests)): AxumState<(Files, Arc<AtomicUsize>)>,
        Path(name): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        requests.fetch_add(1, Ordering::Relaxed);
        let Some(data) = files.get(&name) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let len = data.len();
        let range = headers
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|r| r.strip_prefix("bytes="))
            .unwrap_or_default();
        let (first, last) = match range.split_once('-') {
            Some(("", n)) => (len - n.parse::<usize>().unwrap(), len - 1),
            Some((a, b)) => (a.parse().unwrap(), b.parse::<usize>().unwrap()),
            None => return data.clone().into_response(),
        };
        (
            StatusCode::PARTIAL_CONTENT,
            [(header::CONTENT_RANGE, format!("bytes {first}-{last}/{len}"))],
            data[first..=last].to_vec(),
        )
            .into_response()
    }
    let requests = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/", get(listing))
        .route("/{name}", get(file))
        .with_state((Arc::new(files), Arc::clone(&requests)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    Server { url, requests }
}

fn archive(url: &str, blocks: &[TestBlock], forged: Option<u64>) -> Arc<Archive> {
    let ids: HashMap<u64, BlockId> = blocks
        .iter()
        .map(|b| {
            let root = if forged == Some(b.slot) {
                Hash256::repeat_byte(0xff)
            } else {
                b.root
            };
            let signature = signature(b.slot).serialize().to_vec();
            (b.slot, BlockId { root, signature })
        })
        .collect();
    let cfg = BlockArchiveConfig {
        enabled: true,
        url: url.to_string(),
        range_slots: 16,
        ..BlockArchiveConfig::default()
    };
    Archive::new(
        &cfg,
        Box::new(move |slot| {
            let id = ids.get(&slot).cloned();
            Box::pin(async move { Ok(id) })
        }),
    )
    .unwrap()
}

fn test_chain(spec: &ChainSpec) -> Chain {
    Chain {
        spec: Arc::new(spec.clone()),
        slots_per_epoch: 32,
        slots_per_era: SLOTS_PER_ERA,
    }
}

fn lookups(archive: &Archive, network: &str, result: &str) -> f64 {
    archive
        .metrics
        .lookups
        .with_label_values(&[network, result])
        .get()
}

fn era_files(network: &str, blocks: &[TestBlock]) -> HashMap<String, Vec<u8>> {
    let entries: Vec<_> = blocks
        .iter()
        .map(|b| (b.slot, TYPE_COMPRESSED_SIGNED_BEACON_BLOCK, b.ssz.clone()))
        .collect();
    HashMap::from([(format!("{network}-00001-0123abcd.era"), e2s(&entries, true))])
}

async fn reply(raw: &'static [u8]) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0u8; 4096]).await;
            let _ = stream.write_all(raw).await;
        }
    });
    port
}

#[tokio::test]
async fn fetch_errors_leave_out_the_archive_credentials() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let refused = closed.local_addr().unwrap().port();
    drop(closed);
    let ports = [
        refused,
        reply(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await,
        reply(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n").await,
        reply(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n<a").await,
    ];
    for port in ports {
        let base = format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET");
        let cfg = BlockArchiveConfig {
            enabled: true,
            url: base.clone(),
            listing_url: format!("{base}/?token=QUERYSECRET"),
            ..BlockArchiveConfig::default()
        };
        let archive = Archive::new(&cfg, Box::new(|_| Box::pin(async { Ok(None) }))).unwrap();
        let listing = archive.refresh("net").await.unwrap_err();
        let deadline = Instant::now() + Duration::from_secs(5);
        let tail = archive
            .get_tail(&archive.file_url("net-00001-0123abcd.era"), 8, deadline)
            .await
            .unwrap_err()
            .to_string();
        for err in [listing, tail] {
            for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
                assert!(!err.contains(secret), "{secret} in {err}");
            }
        }
    }
}

#[tokio::test]
async fn serves_proven_window_with_missed_slots() {
    let spec = ChainSpec::mainnet();
    let slots: Vec<u64> = (1..SLOTS_PER_ERA).filter(|s| ![5, 20].contains(s)).collect();
    let blocks = chain(&spec, &slots, &[]);
    let server = serve(era_files("proven", &blocks)).await;
    let archive = archive(&server.url, &blocks, None);

    let window = archive
        .slots("proven", || Ok(test_chain(&spec)), 7)
        .await
        .unwrap()
        .unwrap();
    let mut proven: Vec<u64> = window.keys().copied().collect();
    proven.sort_unstable();
    assert_eq!(proven, (1..=15).collect::<Vec<_>>());
    assert_eq!(window[&7].block.as_ref().unwrap().root, blocks[5].root);
    assert!(window[&5].block.is_none());
    assert_eq!(lookups(&archive, "proven", RESULT_HIT), 1.0);

    let requests = server.requests.load(Ordering::Relaxed);
    let outside = archive
        .slots("proven", || Ok(test_chain(&spec)), 0)
        .await
        .unwrap();
    assert!(outside.is_none());
    assert_eq!(lookups(&archive, "proven", RESULT_UNCOVERED), 1.0);
    assert_eq!(server.requests.load(Ordering::Relaxed), requests);

    let later = archive
        .slots("proven", || Ok(test_chain(&spec)), 20)
        .await
        .unwrap()
        .unwrap();
    assert!(later[&20].block.is_none());
    assert_eq!(
        later[&21].block.as_ref().unwrap().block.parent_root(),
        blocks[17].root
    );
    assert_eq!(lookups(&archive, "proven", RESULT_HIT), 2.0);
}

#[tokio::test]
async fn skips_window_the_beacon_node_disagrees_with() {
    let spec = ChainSpec::mainnet();
    let slots: Vec<u64> = (0..SLOTS_PER_ERA).collect();
    let blocks = chain(&spec, &slots, &[]);
    let server = serve(era_files("forked", &blocks)).await;
    let archive = archive(&server.url, &blocks, Some(16));

    assert!(
        archive
            .slots("forked", || Ok(test_chain(&spec)), 3)
            .await
            .unwrap()
            .is_none()
    );
    let requests = server.requests.load(Ordering::Relaxed);
    assert!(
        archive
            .slots("forked", || Ok(test_chain(&spec)), 4)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(server.requests.load(Ordering::Relaxed), requests);
    assert_eq!(lookups(&archive, "forked", RESULT_NOT_CANONICAL), 2.0);
    assert!(
        archive
            .slots("forked", || Ok(test_chain(&spec)), 40)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn proves_gloas_envelopes_and_withheld_payloads_from_sidecar() {
    let spec = ForkName::Gloas.make_genesis_spec(ChainSpec::mainnet());
    let slots: Vec<u64> = (0..SLOTS_PER_ERA).filter(|s| *s != 9).collect();
    let blocks = chain(&spec, &slots, &[3, 15]);
    let mut files = era_files("gloas", &blocks);
    let envelopes: Vec<_> = blocks
        .iter()
        .filter_map(|b| Some((b.slot, TYPE_COMPRESSED_ENVELOPE, b.envelope.clone()?)))
        .collect();
    files.insert(
        "gloas-00001-0123abcd.envelopes.e2s".into(),
        e2s(&envelopes, false),
    );
    let server = serve(files).await;
    let archive = archive(&server.url, &blocks, None);
    let chain_of = || Ok(test_chain(&spec));

    assert!(archive.has_envelopes("gloas", chain_of, 2).await.unwrap());
    let window = archive.slots("gloas", chain_of, 2).await.unwrap().unwrap();
    let applied = &window[&2];
    assert!(applied.envelope_known);
    let envelope = applied.envelope.as_ref().unwrap();
    assert_eq!(envelope.message.beacon_block_root, blocks[2].root);
    assert!(window[&3].envelope_known && window[&3].envelope.is_none());
    assert!(window[&15].envelope_known && window[&15].envelope.is_none());
    assert!(!window[&9].envelope_known && window[&9].block.is_none());
    assert!(!archive.has_envelopes("gloas", chain_of, 9).await.unwrap());
}

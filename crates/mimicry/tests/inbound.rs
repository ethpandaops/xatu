use std::{net::SocketAddr, time::Duration};

use alloy_primitives::B256;
use alloy_rlp::Decodable;
use anyhow::anyhow;
use futures::{SinkExt, StreamExt};
use reth_chainspec::{Chain, ForkHash, ForkId};
use reth_discv4::{DiscoveryUpdate, Discv4, Discv4Config};
use reth_ecies::stream::ECIESStream;
use reth_eth_wire::{
    EthMessageID, GetPooledTransactions, NewPooledTransactionHashes68, P2PStream, StatusEth69, StatusMessage,
    UnauthedP2PStream, message::RequestPair,
};
use reth_network_peers::{NodeRecord, PeerId, pk2id};
use secp256k1::SecretKey;
use serde_json::{Value, json};
use tokio::{net::TcpStream, sync::oneshot, time::timeout};
use tokio_util::sync::CancellationToken;
use xatu_ethereum::{devp2p, rpcbootstrap::hello};

const MIMICRY_KEY: &str = "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";
const WAIT: Duration = Duration::from_secs(20);

fn mimicry_id() -> anyhow::Result<PeerId> {
    let key: [u8; 32] = alloy_primitives::hex::decode(MIMICRY_KEY)?
        .try_into()
        .map_err(|_| anyhow!("MIMICRY_KEY is not 32 bytes"))?;
    Ok(pk2id(&SecretKey::from_secret_bytes(key)?.public_key()))
}

fn config_with(p2p: &str, bootstrap: &str) -> anyhow::Result<serde_yaml::Value> {
    let yaml = format!(
        "ntpServer: 127.0.0.1:1\ncaptureDelay: 0s\nethereum: {{privateKey: '{MIMICRY_KEY}', bootstrapRpcUrl: '{bootstrap}'}}\np2p: {p2p}\ncoordinator: {{type: static, config: {{nodeRecords: ['enode://dd47aff4da11c82496fec9253a1d2dac8c4abdbf93ff7458cf7965447355c265907b41dbd8c4b1dded6ae28b5a4d2d6b4d3fdad2950e5b6ef56169958b80b450@127.0.0.1:1']}}}}\noutputs: [{{name: stdout, type: stdout}}]"
    );
    Ok(serde_yaml::from_str(&yaml)?)
}

async fn start(config: serde_yaml::Value) -> anyhow::Result<CancellationToken> {
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    let service = xatu_mimicry::service("mimicry", config, shutdown.clone(), ready)?;
    tokio::spawn(service);
    started.await?;
    Ok(shutdown)
}

async fn dial(port: u16, key: &SecretKey) -> anyhow::Result<P2PStream<ECIESStream<TcpStream>>> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await?;
    let ecies = ECIESStream::connect(tcp, *key, mimicry_id()?).await?;
    let (stream, _) = UnauthedP2PStream::new(ecies)
        .handshake(hello(pk2id(&key.public_key()), "Nethermind/v1.36.0"))
        .await?;
    Ok(stream)
}

async fn next_message(
    stream: &mut P2PStream<ECIESStream<TcpStream>>,
    id: EthMessageID,
) -> anyhow::Result<Vec<u8>> {
    timeout(WAIT, async {
        loop {
            let msg = stream
                .next()
                .await
                .ok_or_else(|| anyhow!("connection closed"))??;
            if let Some((&first, body)) = msg.split_first()
                && first == id.to_u8()
            {
                return Ok(body.to_vec());
            }
        }
    })
    .await?
}

#[tokio::test]
async fn a_peer_that_dials_in_gets_a_session_and_its_announced_transactions_are_requested() {
    let [port] = xatu_testutil::free_ports::<1>().unwrap();
    let shutdown = start(config_with(&format!("{{listenAddr: '127.0.0.1:{port}'}}"), "").unwrap())
        .await
        .unwrap();
    let key = SecretKey::new(&mut rand::rng());

    let mut peer = dial(port, &key).await.unwrap();
    let version = peer.shared_capabilities().eth_version().unwrap();
    let status = StatusMessage::Eth69(StatusEth69 {
        version,
        chain: Chain::mainnet(),
        genesis: B256::repeat_byte(1),
        forkid: ForkId {
            hash: ForkHash([7, 0xc9, 0x46, 0x2e]),
            next: 0,
        },
        earliest: 0,
        latest: 1,
        blockhash: B256::repeat_byte(2),
    });
    peer.send(devp2p::encode(EthMessageID::Status, &status))
        .await
        .unwrap();
    next_message(&mut peer, EthMessageID::Status).await.unwrap();
    let announced = B256::repeat_byte(9);
    let hashes = NewPooledTransactionHashes68 {
        types: vec![2],
        sizes: vec![110],
        hashes: vec![announced],
    };
    peer.send(devp2p::encode(EthMessageID::NewPooledTransactionHashes, &hashes))
        .await
        .unwrap();
    let request = next_message(&mut peer, EthMessageID::GetPooledTransactions)
        .await
        .unwrap();
    let request = RequestPair::<GetPooledTransactions>::decode(&mut &request[..]).unwrap();

    assert_eq!(request.message.0, vec![announced]);
    assert!(
        dial(port, &key).await.is_err(),
        "a second session from a connected peer was accepted"
    );
    shutdown.cancel();
}

async fn rpc_node() -> anyhow::Result<String> {
    use axum::{Json, Router, routing::post};
    let head = serde_json::to_value(alloy_consensus::Header {
        number: 24_000_000,
        timestamp: 1_800_000_000,
        ..alloy_consensus::Header::default()
    })?;
    let app = Router::new().route(
        "/",
        post(move |Json(req): Json<Value>| async move {
            let result = match req["method"].as_str() {
                Some("net_version") => json!("1"),
                Some("eth_getBlockByNumber") => head,
                _ => {
                    return Json(json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "error": {"code": -32601, "message": "the method does not exist/is not available"},
                    }));
                }
            };
            Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(format!("http://{addr}"))
}

#[tokio::test]
async fn discovery_v4_advertises_the_node_with_the_bootstrap_chains_fork_id() {
    let key = SecretKey::new(&mut rand::rng());
    let local = NodeRecord::new(SocketAddr::from(([127, 0, 0, 1], 0)), pk2id(&key.public_key()));
    let config = Discv4Config::builder().external_ip_resolver(None).build();
    let (discv4, mut service) = Discv4::bind(local.udp_addr(), local, key, config).await.unwrap();
    let mut updates = service.update_stream();
    let _service = service.spawn();
    let peer = discv4.node_record();

    let [port] = xatu_testutil::free_ports::<1>().unwrap();
    let shutdown = start(config_with(
        &format!(
            "{{listenAddr: '127.0.0.1:{port}', externalIp: 127.0.0.1, discV4: true, bootNodes: ['{peer}']}}"
        ),
        &rpc_node().await.unwrap(),
    )
    .unwrap())
    .await
    .unwrap();
    let advertised = timeout(WAIT, async {
        loop {
            if let Some(DiscoveryUpdate::EnrForkId(record, fork_id)) = updates.next().await
                && record.id == mimicry_id().unwrap()
            {
                return (record, fork_id);
            }
        }
    })
    .await
    .unwrap();

    assert_eq!(
        advertised,
        (
            NodeRecord::new(SocketAddr::from(([127, 0, 0, 1], port)), mimicry_id().unwrap()),
            ForkId {
                hash: ForkHash([7, 0xc9, 0x46, 0x2e]),
                next: 0
            }
        )
    );
    shutdown.cancel();
}

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow};
use reth_chainspec::{EnrForkIdEntry, ForkId};
use reth_discv4::{Discv4, Discv4Config, NatResolver};
use reth_network_peers::{NodeRecord, hoodi_nodes, mainnet_nodes, pk2id, sepolia_nodes};
use tokio::net::{TcpListener, TcpStream};

use crate::{Tasks, cache::SharedCache, client, config::P2pConfig, context::Context, metrics::METRICS, peer};

const FORK_ID_REFRESH: Duration = Duration::from_secs(60);
const ENR_FORK_ID_KEY: &[u8] = b"eth";

pub(crate) async fn start(
    config: &P2pConfig,
    ctx: Arc<Context>,
    cache: SharedCache,
    tasks: &Tasks,
) -> Result<()> {
    let addr: SocketAddr = config.listen_addr.parse()?;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow!("listen tcp {addr}: {e}"))?;
    let addr = listener.local_addr()?;
    if config.disc_v4 {
        start_discv4(config, addr, &ctx, tasks).await?;
    }
    tracing::info!(address = %addr, max_inbound_peers = config.max_inbound_peers, "Accepting execution P2P peers");
    let active = Arc::new(AtomicUsize::new(0));
    let max = config.max_inbound_peers;
    let session_tasks = tasks.clone();
    tasks.spawn(async move {
        loop {
            let (tcp, remote) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(e) => {
                    tracing::debug!(error = %e, "failed to accept execution P2P connection");
                    continue;
                }
            };
            if active.fetch_add(1, Ordering::AcqRel) >= max {
                active.fetch_sub(1, Ordering::AcqRel);
                inbound("full");
                continue;
            }
            let (ctx, cache, active) = (ctx.clone(), cache.clone(), active.clone());
            session_tasks.spawn(async move {
                Box::pin(serve(tcp, remote, ctx, cache)).await;
                active.fetch_sub(1, Ordering::AcqRel);
            });
        }
    });
    Ok(())
}

fn inbound(result: &str) {
    METRICS.inbound_connections.with_label_values(&[result]).inc();
}

async fn serve(tcp: TcpStream, remote: SocketAddr, ctx: Arc<Context>, cache: SharedCache) {
    let stream = match client::accept(tcp, &ctx.key).await {
        Ok(stream) => stream,
        Err(e) => {
            inbound("handshake_failed");
            tracing::debug!(error = %e, remote = %remote, "inbound peer failed");
            return;
        }
    };
    let peer = match Box::pin(peer::accept(ctx, cache, stream, remote)).await {
        Ok(peer) => peer,
        Err(e) => {
            inbound("rejected");
            tracing::debug!(error = %e, remote = %remote, "inbound peer failed");
            return;
        }
    };
    inbound("accepted");
    let end = Box::pin(peer.run()).await;
    tracing::debug!(error = %end.error, remote = %remote, "inbound peer failed");
}

struct TerminateOnDrop(Discv4);

impl Drop for TerminateOnDrop {
    fn drop(&mut self) {
        self.0.terminate();
    }
}

fn default_boot_nodes(network_id: u64) -> Vec<NodeRecord> {
    match network_id {
        1 => mainnet_nodes(),
        11_155_111 => sepolia_nodes(),
        560_048 => hoodi_nodes(),
        _ => Vec::new(),
    }
}

async fn start_discv4(
    config: &P2pConfig,
    listen: SocketAddr,
    ctx: &Arc<Context>,
    tasks: &Tasks,
) -> Result<()> {
    let bootstrap = ctx
        .bootstrap
        .clone()
        .ok_or_else(|| anyhow!("discV4 needs ethereum.bootstrapRpcUrl"))?;
    let status = bootstrap
        .current_status()
        .await
        .context("read the fork ID to advertise")?;
    let boot_nodes = if config.boot_nodes.is_empty() {
        default_boot_nodes(status.network_id())
    } else {
        config
            .boot_nodes
            .iter()
            .map(|n| n.parse().map_err(|e| anyhow!("bootNodes {n:?}: {e}")))
            .collect::<Result<_>>()?
    };
    let (address, resolver) = match config.external_ip {
        Some(ip) => (ip, None),
        None => (Ipv4Addr::UNSPECIFIED.into(), Some(NatResolver::PublicIp)),
    };
    let local = NodeRecord {
        address,
        tcp_port: listen.port(),
        udp_port: listen.port(),
        id: pk2id(&ctx.key.public_key()),
    };
    let mut fork_id = status.fork_id();
    let discv4_config = Discv4Config::builder()
        .add_boot_nodes(boot_nodes)
        .external_ip_resolver(resolver)
        .add_eip868_pair(ENR_FORK_ID_KEY, EnrForkIdEntry::from(fork_id))
        .build();
    let discv4 = Discv4::spawn(listen, local, ctx.key, discv4_config)
        .await
        .map_err(|e| anyhow!("listen udp {listen}: {e}"))?;
    tracing::info!(enode = %local, fork_id = ?fork_id, "Started discovery v4");
    tasks.spawn(async move {
        let discv4 = TerminateOnDrop(discv4);
        let mut advertised = local;
        let mut tick = tokio::time::interval(FORK_ID_REFRESH);
        loop {
            tick.tick().await;
            let record = discv4.0.node_record();
            if record != advertised {
                advertised = record;
                tracing::info!(enode = %record, "Advertising a new node record");
            }
            match bootstrap.current_status().await {
                Ok(status) if status.fork_id() != fork_id => {
                    fork_id = status.fork_id();
                    advertise(&discv4.0, fork_id);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "failed to refresh the advertised fork ID"),
            }
        }
    });
    Ok(())
}

fn advertise(discv4: &Discv4, fork_id: ForkId) {
    tracing::info!(fork_id = ?fork_id, "Advertising a new fork ID");
    discv4.set_eip868_rlp(ENR_FORK_ID_KEY.to_vec(), EnrForkIdEntry::from(fork_id));
}

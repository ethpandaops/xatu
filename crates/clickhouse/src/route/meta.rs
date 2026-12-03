use std::collections::HashMap;

use xatu_proto::xatu::{
    ClientMeta, DecoratedEvent, ModuleName,
    client_meta::ethereum::{Consensus, Execution, Network},
    server_meta::{Client as ServerClient, Geo},
};

static EMPTY_LABELS: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);

pub struct MetaView<'a> {
    client: Option<&'a ClientMeta>,
    server_client: Option<&'a ServerClient>,
    geo: Option<&'a Geo>,
    network: Option<&'a Network>,
    consensus: Option<&'a Consensus>,
    execution: Option<&'a Execution>,
}

impl<'a> MetaView<'a> {
    pub fn new(event: &'a DecoratedEvent) -> Option<Self> {
        let meta = event.meta.as_ref()?;
        let client = meta.client.as_ref();
        let server_client = meta.server.as_ref().and_then(|s| s.client.as_ref());
        let ethereum = client.and_then(|c| c.ethereum.as_ref());
        Some(Self {
            client,
            server_client,
            geo: server_client.and_then(|c| c.geo.as_ref()),
            network: ethereum.and_then(|e| e.network.as_ref()),
            consensus: ethereum.and_then(|e| e.consensus.as_ref()),
            execution: ethereum.and_then(|e| e.execution.as_ref()),
        })
    }

    pub fn client_name(&self) -> &'a str {
        self.client.map_or("", |c| c.name.as_str())
    }

    pub fn client_id(&self) -> &'a str {
        self.client.map_or("", |c| c.id.as_str())
    }

    pub fn client_version(&self) -> &'a str {
        self.client.map_or("", |c| c.version.as_str())
    }

    pub fn client_implementation(&self) -> &'a str {
        self.client.map_or("", |c| c.implementation.as_str())
    }

    pub fn client_os(&self) -> &'a str {
        self.client.map_or("", |c| c.os.as_str())
    }

    pub fn client_clock_drift_ms(&self) -> Option<i64> {
        self.client
            .and_then(|c| c.clock_drift_ms.as_ref())
            .map(|d| d.value)
    }

    pub fn client_module_name(&self) -> String {
        let raw = self.client.map_or(0, |c| c.module_name);
        ModuleName::try_from(raw).map_or_else(|_| raw.to_string(), |m| m.as_str_name().to_string())
    }

    pub fn client_ip(&self) -> &'a str {
        self.server_client.map_or("", |c| c.ip.as_str())
    }

    pub fn geo_city(&self) -> &'a str {
        self.geo.map_or("", |g| g.city.as_str())
    }

    pub fn geo_country(&self) -> &'a str {
        self.geo.map_or("", |g| g.country.as_str())
    }

    pub fn geo_country_code(&self) -> &'a str {
        self.geo.map_or("", |g| g.country_code.as_str())
    }

    pub fn geo_continent_code(&self) -> &'a str {
        self.geo.map_or("", |g| g.continent_code.as_str())
    }

    pub fn geo_longitude(&self) -> f64 {
        self.geo.map_or(0.0, |g| g.longitude)
    }

    pub fn geo_latitude(&self) -> f64 {
        self.geo.map_or(0.0, |g| g.latitude)
    }

    pub fn geo_asn(&self) -> u32 {
        self.geo.map_or(0, |g| g.autonomous_system_number)
    }

    pub fn geo_aso(&self) -> &'a str {
        self.geo.map_or("", |g| g.autonomous_system_organization.as_str())
    }

    pub fn network_id(&self) -> u64 {
        self.network.map_or(0, |n| n.id)
    }

    pub fn network_name(&self) -> &'a str {
        self.network.map_or("", |n| n.name.as_str())
    }

    pub fn consensus_implementation(&self) -> &'a str {
        self.consensus.map_or("", |c| c.implementation.as_str())
    }

    pub fn consensus_version(&self) -> &'a str {
        self.consensus.map_or("", |c| c.version.as_str())
    }

    pub fn execution_implementation(&self) -> &'a str {
        self.execution.map_or("", |e| e.implementation.as_str())
    }

    pub fn execution_version(&self) -> &'a str {
        self.execution.map_or("", |e| e.version.as_str())
    }

    pub fn execution_version_major(&self) -> &'a str {
        self.execution.map_or("", |e| e.version_major.as_str())
    }

    pub fn execution_version_minor(&self) -> &'a str {
        self.execution.map_or("", |e| e.version_minor.as_str())
    }

    pub fn execution_version_patch(&self) -> &'a str {
        self.execution.map_or("", |e| e.version_patch.as_str())
    }

    pub fn execution_fork_id_hash(&self) -> &'a str {
        self.execution
            .and_then(|e| e.fork_id.as_ref())
            .map_or("", |f| f.hash.as_str())
    }

    pub fn execution_fork_id_next(&self) -> &'a str {
        self.execution
            .and_then(|e| e.fork_id.as_ref())
            .map_or("", |f| f.next.as_str())
    }

    pub fn labels(&self) -> &'a HashMap<String, String> {
        self.client.map_or(&*EMPTY_LABELS, |c| &c.labels)
    }
}

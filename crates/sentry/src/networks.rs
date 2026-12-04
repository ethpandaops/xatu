pub(crate) const NETWORK_NAME_NONE: &str = "none";
pub(crate) const NETWORK_NAME_UNKNOWN: &str = "unknown";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Network {
    pub(crate) name: String,
    pub(crate) id: u64,
}

impl Network {
    pub(crate) fn none() -> Self {
        Self {
            name: NETWORK_NAME_NONE.to_string(),
            id: 0,
        }
    }
}

pub(crate) fn derive_from_genesis_root(root: &str) -> Network {
    let (id, name) = xatu_common::networks::from_genesis_root(root).unwrap_or((0, NETWORK_NAME_UNKNOWN));
    Network {
        name: name.to_string(),
        id,
    }
}

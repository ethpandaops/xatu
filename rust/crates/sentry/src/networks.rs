pub(crate) const NETWORK_NAME_NONE: &str = "none";
pub(crate) const NETWORK_NAME_UNKNOWN: &str = "unknown";

const GENESIS_ROOTS: &[(&str, u64)] = &[
    (
        "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95",
        1,
    ),
    (
        "0x043db0d9a83813551ee2f33450d23797757d430911a9320530ad8a0eabc43efb",
        5,
    ),
    (
        "0xd8ea171f3c94aea21ebc42a1ed61052acf3f9209c00e4efbaaddac09ed9b8078",
        11_155_111,
    ),
    (
        "0x9143aa7c615a7f7115e2b6aac319c03529df8242ae705fba9df39b79c59fa8b1",
        17000,
    ),
    (
        "0x212f13fc4df078b6cb7db228f1c8307566dcecf900867401a92023d7ba99cb5f",
        560_048,
    ),
];

const NETWORK_IDS: &[(u64, &str)] = &[
    (1, "mainnet"),
    (5, "goerli"),
    (11_155_111, "sepolia"),
    (17000, "holesky"),
    (560_048, "hoodi"),
];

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

pub(crate) fn derive_from_id(id: u64) -> Network {
    let name = NETWORK_IDS
        .iter()
        .find(|(i, _)| *i == id)
        .map_or(NETWORK_NAME_UNKNOWN, |(_, n)| *n);
    Network {
        name: name.to_string(),
        id,
    }
}

pub(crate) fn derive_from_genesis_root(root: &str) -> Network {
    GENESIS_ROOTS.iter().find(|(r, _)| *r == root).map_or_else(
        || Network {
            name: NETWORK_NAME_UNKNOWN.to_string(),
            id: 0,
        },
        |(_, id)| derive_from_id(*id),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_known_and_unknown_networks() {
        assert_eq!(
            derive_from_genesis_root("0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95"),
            Network {
                name: "mainnet".into(),
                id: 1
            }
        );
        assert_eq!(derive_from_genesis_root("0x00").name, "unknown");
        assert_eq!(derive_from_id(42).name, "unknown");
    }
}

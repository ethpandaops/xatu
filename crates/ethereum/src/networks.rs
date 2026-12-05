/// A known public Ethereum network.
pub struct Network {
    pub chain_id: u64,
    pub name: &'static str,
    /// Lowercase hex with `0x`.
    pub genesis_validators_root: &'static str,
    /// The beacon chain genesis, in Unix seconds.
    pub genesis_time: u64,
}

const NETWORKS: &[Network] = &[
    Network {
        chain_id: 1,
        name: "mainnet",
        genesis_validators_root: "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95",
        genesis_time: 1_606_824_023,
    },
    Network {
        chain_id: 5,
        name: "goerli",
        genesis_validators_root: "0x043db0d9a83813551ee2f33450d23797757d430911a9320530ad8a0eabc43efb",
        genesis_time: 1_616_508_000,
    },
    Network {
        chain_id: 11_155_111,
        name: "sepolia",
        genesis_validators_root: "0xd8ea171f3c94aea21ebc42a1ed61052acf3f9209c00e4efbaaddac09ed9b8078",
        genesis_time: 1_655_733_600,
    },
    Network {
        chain_id: 17_000,
        name: "holesky",
        genesis_validators_root: "0x9143aa7c615a7f7115e2b6aac319c03529df8242ae705fba9df39b79c59fa8b1",
        genesis_time: 1_695_902_400,
    },
    Network {
        chain_id: 560_048,
        name: "hoodi",
        genesis_validators_root: "0x212f13fc4df078b6cb7db228f1c8307566dcecf900867401a92023d7ba99cb5f",
        genesis_time: 1_742_213_400,
    },
];

/// The name of the known Ethereum network with chain id `id`.
pub fn name(id: u64) -> Option<&'static str> {
    NETWORKS.iter().find(|n| n.chain_id == id).map(|n| n.name)
}

/// The chain id and name of the known Ethereum network whose genesis
/// validators root is `root` (lowercase hex with `0x`).
pub fn from_genesis_root(root: &str) -> Option<(u64, &'static str)> {
    NETWORKS
        .iter()
        .find(|n| n.genesis_validators_root == root)
        .map(|n| (n.chain_id, n.name))
}

/// The known Ethereum network called `name`.
pub fn by_name(name: &str) -> Option<&'static Network> {
    NETWORKS.iter().find(|n| n.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_known_and_unknown_networks() {
        assert_eq!(
            from_genesis_root("0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95"),
            Some((1, "mainnet"))
        );
        assert_eq!(from_genesis_root("0x00"), None);
        assert_eq!(name(560_048), Some("hoodi"));
        assert_eq!(name(42), None);
    }
}

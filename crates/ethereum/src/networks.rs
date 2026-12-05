const NETWORKS: &[(u64, &str, &str)] = &[
    (
        1,
        "mainnet",
        "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95",
    ),
    (
        5,
        "goerli",
        "0x043db0d9a83813551ee2f33450d23797757d430911a9320530ad8a0eabc43efb",
    ),
    (
        11_155_111,
        "sepolia",
        "0xd8ea171f3c94aea21ebc42a1ed61052acf3f9209c00e4efbaaddac09ed9b8078",
    ),
    (
        17_000,
        "holesky",
        "0x9143aa7c615a7f7115e2b6aac319c03529df8242ae705fba9df39b79c59fa8b1",
    ),
    (
        560_048,
        "hoodi",
        "0x212f13fc4df078b6cb7db228f1c8307566dcecf900867401a92023d7ba99cb5f",
    ),
];

/// The name of the known Ethereum network with chain id `id`.
pub fn name(id: u64) -> Option<&'static str> {
    NETWORKS.iter().find(|n| n.0 == id).map(|n| n.1)
}

/// The chain id and name of the known Ethereum network whose genesis
/// validators root is `root` (lowercase hex with `0x`).
pub fn from_genesis_root(root: &str) -> Option<(u64, &'static str)> {
    NETWORKS.iter().find(|n| n.2 == root).map(|n| (n.0, n.1))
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

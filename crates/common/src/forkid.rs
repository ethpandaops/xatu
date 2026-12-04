use alloy_primitives::B256;
use reth_chainspec::ForkHash;
use serde_json::{Map, Value};

/// The EIP-2124 fork hashes of an execution chain from its `genesis.json`: the hash at genesis, then one more
/// for each later fork in activation order, so a peer at any point of the schedule matches.
pub struct ForkHashes {
    pub all: Vec<ForkHash>,
    /// The hash at `now`, the one the chain's nodes advertise.
    pub current: ForkHash,
}

/// Every non-zero `*Block` field of the genesis `config` is a block fork and every `*Time` field later than
/// genesis a time fork, including forks the client implementation defines beyond go-ethereum's, such as
/// daisugi-devnet-0's `eip8288PrototypeTime` that Nethermind counts. Block forks come first, as in
/// go-ethereum's `forkid.NewID`, and are taken as passed.
pub fn fork_hashes(
    genesis_hash: B256,
    genesis_time: u64,
    config: &Map<String, Value>,
    now: u64,
) -> ForkHashes {
    let forks = |suffix: &str, after: u64| {
        let mut forks: Vec<u64> = config
            .iter()
            .filter(|(key, _)| key.ends_with(suffix))
            .filter_map(|(_, value)| value.as_u64())
            .filter(|fork| *fork > after)
            .collect();
        forks.sort_unstable();
        forks.dedup();
        forks
    };
    let blocks = forks("Block", 0);
    let times = forks("Time", genesis_time);
    let mut hash = ForkHash::from(genesis_hash);
    let mut all = vec![hash];
    let mut current = hash;
    for (fork, passed) in blocks
        .iter()
        .map(|b| (*b, true))
        .chain(times.iter().map(|t| (*t, *t <= now)))
    {
        hash += fork;
        all.push(hash);
        if passed {
            current = hash;
        }
    }
    ForkHashes { all, current }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::b256;

    use super::*;

    const DAISUGI_GENESIS: B256 = b256!("0x3c3a46744395b7beae03e0f994ec80c46d1b8d7646aced7e7b0501dcded7765d");

    fn hex(hash: ForkHash) -> String {
        format!("0x{}", alloy_primitives::hex::encode(hash.0))
    }

    #[test]
    fn daisugi_devnet_0_counts_the_eip8288_prototype_time_as_nethermind_does() {
        let raw = include_bytes!("../testdata/daisugi-devnet-0-genesis.json");
        let genesis: alloy_genesis::Genesis = serde_json::from_slice(raw).unwrap_or_default();
        let config: Value = serde_json::from_slice(raw).unwrap_or_default();
        let config = config["config"].as_object().cloned().unwrap_or_default();
        let time = genesis.timestamp;
        let hash = reth_chainspec::ChainSpec::from_genesis(genesis).genesis_hash();
        assert_eq!(hash, DAISUGI_GENESIS);

        let hashes = fork_hashes(hash, time, &config, 1_796_000_000);
        assert_eq!(
            hashes.all.into_iter().map(hex).collect::<Vec<_>>(),
            ["0x7a7ae484", "0x82aa1e1e"]
        );
        assert_eq!(hex(hashes.current), "0x82aa1e1e");
        let before = fork_hashes(hash, time, &config, 1_795_017_839);
        assert_eq!(hex(before.current), "0x7a7ae484");
    }

    #[test]
    fn block_forks_precede_time_forks() {
        let config: Map<String, Value> =
            serde_json::from_str(r#"{"bTime":20,"aBlock":5,"cTime":10,"dBlock":5}"#).unwrap_or_default();
        let hashes = fork_hashes(DAISUGI_GENESIS, 0, &config, 15);
        let mut want = ForkHash::from(DAISUGI_GENESIS);
        let mut steps = vec![want];
        for fork in [5u64, 10, 20] {
            want += fork;
            steps.push(want);
        }
        assert_eq!(hashes.all, steps);
        assert_eq!(hashes.current, steps[2]);
    }
}

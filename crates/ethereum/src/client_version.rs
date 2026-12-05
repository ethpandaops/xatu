use std::sync::LazyLock;

use regex::Regex;

/// The client a node's version string names, such as `lighthouse` for
/// `Lighthouse/v8.0.0-abc/x86_64-linux`: a known client name it contains, else
/// the `<name>/<version>` prefix name, else `unknown`.
pub fn client_from_version(version: &str) -> String {
    const IDS: &[&str] = &[
        "tysm",
        "caplin",
        "lighthouse",
        "nimbus",
        "teku",
        "prysm",
        "lodestar",
        "grandine",
        "silver",
        "geth",
        "besu",
        "nethermind",
        "erigon",
        "reth",
        "ethereumjs",
        "ethrex",
    ];
    let lower = version.to_lowercase();
    if let Some(id) = IDS.iter().find(|id| lower.contains(*id)) {
        return (*id).to_string();
    }
    if let Some((name, rest)) = lower.split_once('/') {
        let valid_name = (2..=32).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        if valid_name && rest.starts_with(|c: char| c.is_ascii_digit()) {
            return name.to_string();
        }
    }
    "unknown".to_string()
}

/// The parts of an execution client version such as
/// `Geth/v1.16.4-stable-41714b49/linux-amd64/go1.24.7`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExecutionClientVersion<'a> {
    /// `Geth`: the first non-empty `/` part, or the whole version when it has none.
    pub implementation: &'a str,
    /// `1.16.4-stable-41714b49`: the second non-empty `/` part without a leading `v`.
    pub version: &'a str,
    /// `1`: the first non-empty `.` part of `version` up to its first `-` or `+`.
    pub major: &'a str,
    /// `16`: the second such part.
    pub minor: &'a str,
    /// `4`: the third such part.
    pub patch: &'a str,
}

/// Splits an execution client version, as `web3_clientVersion` returns it,
/// into its parts.
pub fn parse_execution_client_version(client_version: &str) -> ExecutionClientVersion<'_> {
    let mut parts = client_version.split('/').filter(|p| !p.is_empty());
    let Some(implementation) = parts.next() else {
        return ExecutionClientVersion {
            implementation: client_version,
            ..ExecutionClientVersion::default()
        };
    };
    let Some(version) = parts.next() else {
        return ExecutionClientVersion {
            implementation,
            ..ExecutionClientVersion::default()
        };
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut numbers = core.split('.').filter(|p| !p.is_empty());
    ExecutionClientVersion {
        implementation,
        version,
        major: numbers.next().unwrap_or(""),
        minor: numbers.next().unwrap_or(""),
        patch: numbers.next().unwrap_or(""),
    }
}

/// The major, minor and patch parts of `version`, such as `1`, `16` and `4`
/// for `1.16.4-stable`: the text before the first `.`, the text between the
/// first and second `.`, and the rest up to its first `-`, `+` or space.
pub fn split_semver(version: &str) -> (&str, &str, &str) {
    let mut parts = version.splitn(3, '.');
    let major = parts.next().unwrap_or("");
    let minor = parts.next().unwrap_or("");
    let patch = parts.next().unwrap_or("");
    (
        major,
        minor,
        patch.find(['-', '+', ' ']).map_or(patch, |i| &patch[..i]),
    )
}

static SEMVER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d+\.\d+\.\d+").ok());

/// The first `<major>.<minor>.<patch>` number triple in `text`, or an empty
/// string when it has none.
pub fn find_semver(text: &str) -> &str {
    SEMVER
        .as_ref()
        .and_then(|re| re.find(text))
        .map_or("", |m| m.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_names_match_ethcore() {
        assert_eq!(
            client_from_version("Lighthouse/v8.0.0-abc/x86_64-linux"),
            "lighthouse"
        );
        assert_eq!(client_from_version("Prysm/v6.0.0"), "prysm");
        assert_eq!(client_from_version("erigon/caplin"), "caplin");
        assert_eq!(client_from_version("foo/v1.2"), "foo");
        assert_eq!(client_from_version("ethlambda/v1.0.0"), "ethlambda");
        assert_eq!(client_from_version("whatever"), "unknown");
        assert_eq!(client_from_version("???"), "unknown");
    }

    #[test]
    fn parses_execution_client_versions() {
        assert_eq!(
            parse_execution_client_version("Geth/v1.16.4-stable-41714b49/linux-amd64/go1.24.7"),
            ExecutionClientVersion {
                implementation: "Geth",
                version: "1.16.4-stable-41714b49",
                major: "1",
                minor: "16",
                patch: "4",
            }
        );
        assert_eq!(
            parse_execution_client_version("Nethermind/v1.32.4+1c4c7c0a/linux-x64"),
            ExecutionClientVersion {
                implementation: "Nethermind",
                version: "1.32.4+1c4c7c0a",
                major: "1",
                minor: "32",
                patch: "4",
            }
        );
        assert_eq!(parse_execution_client_version("reth").implementation, "reth");
    }

    #[test]
    fn semver_keeps_release_only() {
        assert_eq!(find_semver("v1.16.0-stable-abc123/linux-amd64/go1.24"), "1.16.0");
        assert_eq!(find_semver("nothing"), "");
    }
}

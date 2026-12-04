use xatu_proto::xatu::{ClientMeta, ModuleName};

pub const IMPLEMENTATION: &str = "Xatu";
pub const RELEASE: &str = match option_env!("XATU_RELEASE") {
    Some(v) => v,
    None => "dev",
};
pub const GIT_COMMIT: &str = match option_env!("XATU_GIT_COMMIT") {
    Some(v) => v,
    None => "dev",
};

pub fn short() -> String {
    format!("{RELEASE}-{GIT_COMMIT}")
}

pub fn full() -> String {
    format!("{IMPLEMENTATION}/{}", short())
}

pub fn implementation_lower() -> String {
    IMPLEMENTATION.to_lowercase()
}

pub fn with_component(component: &str) -> String {
    format!(
        "{}-{}",
        implementation_lower(),
        component.to_lowercase().replace('_', "-")
    )
}

pub fn os() -> &'static str {
    std::env::consts::OS
}

pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

pub fn full_with_platform() -> String {
    format!("{}/{}/{}", full(), os(), arch())
}

/// The client metadata every component sets: `name`, `id`, `module` and this
/// build's version, implementation and OS.
pub fn client_meta(name: impl Into<String>, id: impl Into<String>, module: ModuleName) -> ClientMeta {
    ClientMeta {
        name: name.into(),
        version: short(),
        id: id.into(),
        implementation: IMPLEMENTATION.to_string(),
        os: os().to_string(),
        module_name: module as i32,
        ..ClientMeta::default()
    }
}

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
}

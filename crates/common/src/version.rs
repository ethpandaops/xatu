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

pub fn full_with_module(module: &str) -> String {
    format!("{}/{}", with_component(module), short())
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

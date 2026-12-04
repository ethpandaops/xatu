pub mod config;
mod consumoor;
pub mod metrics;
pub mod source;

use std::path::PathBuf;

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(long, default_value = "consumoor.yaml")]
    pub config: PathBuf,
    /// sets the metrics address (env: `METRICS_ADDR`)
    #[arg(long = "metrics-addr")]
    pub metrics_addr: Option<String>,
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> anyhow::Result<()> {
    let mut cfg: config::Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &cfg.logging, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    let env_addr = std::env::var("METRICS_ADDR").ok().filter(|v| !v.is_empty());
    if let Some(addr) = args.metrics_addr.filter(|v| !v.is_empty()).or(env_addr) {
        cfg.metrics_addr = addr;
    }
    consumoor::run(cfg).await?;
    tracing::info!("Xatu consumoor exited - cya!");
    Ok(())
}

pub fn parity_config(path: &std::path::Path) -> anyhow::Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<config::Config>(path)?;
    let cfg: config::Config = xatu_common::config::load(path)?;
    Ok((serde_json::to_value(&cfg)?, ignored))
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: parity_config <config.yaml>"))?;
    xatu_clickhouse::sink::register();
    let (effective, ignored) = xatu_cannon::parity_config(std::path::Path::new(&path))?;
    xatu_common::parity::print(&effective, &ignored)
}

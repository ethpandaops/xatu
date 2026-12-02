use std::path::Path;

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::output;

/// Decodes `path` like [`crate::config::load`] and returns every key Rust ignored,
/// as dotted paths. A key Go reads but Rust ignores is a parity gap.
pub fn ignored_keys<T: DeserializeOwned>(path: &Path) -> Result<Vec<String>> {
    let expanded = crate::config::expand_env(&crate::config::read(path)?)?;
    let value = crate::config::parse_yaml(&expanded)?;
    let mut ignored = Vec::new();
    let _: T = serde_ignored::deserialize(value, |p| ignored.push(p.to_string()))
        .with_context(|| format!("parsing config {}", path.display()))?;
    Ok(ignored)
}

/// Resolves each output's raw `config` block into its typed sink config with
/// defaults, the way the sink constructors do, so defaults can be compared.
pub fn outputs(configs: &[output::Config]) -> Result<Value> {
    let mut out = Vec::with_capacity(configs.len());
    for c in configs {
        let typed = match c.sink_type.as_str() {
            _ if c.config.as_ref().is_none_or(serde_yaml::Value::is_null) => Value::Null,
            "stdout" => to_json(&output::decode::<output::stdout::Config>(&c.config)?)?,
            "http" => to_json(&output::decode::<output::http::Config>(&c.config)?)?,
            "xatu" => to_json(&output::decode::<output::xatu::Config>(&c.config)?)?,
            "kafka" => to_json(&output::decode::<output::kafka::Config>(&c.config)?)?,
            output::s3blobstore::SINK_TYPE => {
                to_json(&output::decode::<output::s3blobstore::Config>(&c.config)?)?
            }
            other => match output::registered(other) {
                Some((_, resolve)) => resolve(c.config.as_ref())?,
                None => serde_json::to_value(&c.config)?,
            },
        };
        out.push(json!({
            "name": c.name,
            "type": c.sink_type,
            "config": typed,
            "filter": c.filter,
            "shippingMethod": c.shipping_method,
        }));
    }
    Ok(Value::Array(out))
}

pub fn to_json<T: Serialize>(v: &T) -> Result<Value> {
    Ok(serde_json::to_value(v)?)
}

/// Prints `{"effective": ..., "ignored": [...]}` for a crate's `parity_config` example.
pub fn print(effective: &Value, ignored: &[String]) -> Result<()> {
    let doc = json!({ "effective": effective, "ignored": ignored });
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &doc)?;
    std::io::Write::write_all(&mut stdout, b"\n")?;
    Ok(())
}

//! Generates the per-table `ClickHouse` code under `src/route/generated/`.
//!
//! Inputs: the live `ClickHouse` schema (`system.columns` of the `*_local`
//! tables, optionally cached with `--schema-cache`), the proto descriptors
//! (`xatu_proto::FILE_DESCRIPTOR_SET`) and the mapping spec `routes.yaml`.
//! Every table gets a columnar `Batch` (one typed column per table column) and
//! the shared `meta_*` metadata appends; tables not marked `custom` also get
//! their route, predicate and `Flatten` impl.
//!
//! Column resolution, in order:
//! 1. `updated_date_time` is the flatten time; `meta_*` columns come from the
//!    shared metadata (`aliases` apply to tables without it).
//! 2. An explicit `columns:` entry (an expression, see below).
//! 3. Convention: the column name (and its `synonyms` and `strip_prefix`
//!    variants) is split on `_` and matched as a field path, longest field
//!    name first, against `let` values named as a prefix, the `each` item,
//!    `additional` (first when `additional_first`), any `BlockIdentifier` of
//!    the additional data, the payload, then `roots`; `event_*` columns
//!    resolve against `DecoratedEvent.event`. `message`/`data` wrappers may be
//!    skipped. Wrapper types unwrap, `SlotV2`/`EpochV2` yield their number,
//!    and the value is converted to the column type (`Timestamp` to
//!    `DateTime`, numbers narrowed or widened, enums to names, empty strings to
//!    `NULL` for `Nullable(String)`, `NULL` when an optional parent is absent).
//!    A `convert` entry (table or global) wraps the resolved value in a named
//!    transform.
//!
//! Expressions: paths rooted at `payload`, `additional`, `server` (the
//! server's additional data for the event), `event`, `meta`, `client`, `item`
//! or a `$let`; string and integer literals; and calls to the transform
//! library in `funcs.rs` (`some`, `when`, `or`, `or_default`, `pluck`,
//! `pluck_opt`, `last_where`, `is_set`, `enum_short`, `nanos`, plus the named
//! helpers in `route/transform.rs`).
//! `require` lists paths that make the event invalid when nil or empty;
//! `a?.b` only checks `b` when `a` is present, `path => text` replaces the
//! default `nil path` error text, and `a unless cond` only checks `a` when
//! `cond` is false.
//!
//! `telemetry` tables (client telemetry received over OTLP) flatten events
//! without the `event` envelope check, reject any `*unix_ns` wrapper beyond the
//! `DateTime64(9)` range, look through `time` and `at` as well as `message` and
//! `data`, and resolve `X_date_time` columns from the telemetry time `X` or the
//! `X_unix_ns` wrapper.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::{Deserialize, Serialize};

mod flatten;
mod funcs;
mod spec;
mod value;

const PREFIXES: &[&str] = &[
    "beacon_api_eth_",
    "beacon_synthetic_",
    "canonical_beacon_",
    "canonical_execution_",
    "consensus_engine_",
    "execution_block_metrics",
    "execution_engine_",
    "execution_mpt_depth",
    "execution_state_size",
    "mempool_transaction",
    "mempool_blob_transaction_announcement",
    "libp2p_",
    "mev_",
    "node_record_",
    "otel_",
];

const EXCLUDED_TABLES: &[&str] = &[
    "canonical_execution_four_byte_counts_migrate_bak",
    "canonical_execution_transaction_structlog",
    "canonical_execution_transaction_structlog_agg",
];

const NO_METADATA_PREFIXES: &[&str] = &["canonical_execution_"];

#[derive(Debug, Parser)]
struct Args {
    #[arg(long, default_value = "http://localhost:8123")]
    url: String,
    #[arg(long, default_value = "default")]
    database: String,
    #[arg(long, default_value = "default")]
    user: String,
    #[arg(long, default_value = "")]
    password: String,
    #[arg(long, default_value = "crates/clickhouse/src/route/generated")]
    out: PathBuf,
    /// Declarative per-table mapping spec.
    #[arg(long, default_value = "crates/clickhouse/routes.yaml")]
    spec: PathBuf,
    /// Reads the schema from this JSON file when it exists, otherwise writes it
    /// there after querying `ClickHouse`.
    #[arg(long)]
    schema_cache: Option<PathBuf>,
    /// Emits batch-only modules for spec tables that fail to generate instead of
    /// aborting (used while migrating hand-written routes).
    #[arg(long)]
    lenient: bool,
}

#[derive(Debug, clickhouse::Row, Deserialize, Serialize)]
struct ColumnRow {
    table: String,
    name: String,
    #[serde(rename = "type")]
    ch_type: String,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Str,
    Fixed(usize),
    Scalar(&'static str),
    DateTime,
    DateTime64(u8),
    Ipv6,
    Ipv4,
    Uuid,
    U256,
    Decimal(u8, u8),
    Nullable(Box<Kind>),
    Arr(String),
    Map(&'static str, &'static str),
}

impl Kind {
    fn rust_type(&self) -> String {
        match self {
            Self::Str => "StrCol".into(),
            Self::Fixed(n) => format!("FixedStr<{n}>"),
            Self::Scalar(t) => format!("Col<{t}>"),
            Self::DateTime => "DateTime".into(),
            Self::DateTime64(p) => format!("DateTime64<{p}>"),
            Self::Ipv6 => "Col<Ipv6Addr>".into(),
            Self::Ipv4 => "Col<Ipv4Addr>".into(),
            Self::Uuid => "Col<uuid::Uuid>".into(),
            Self::U256 => "UInt256".into(),
            Self::Decimal(p, s) => format!("Decimal<{p}, {s}>"),
            Self::Nullable(inner) => format!("Nullable<{}>", inner.rust_type()),
            Self::Arr(elem) => format!("Arr<{elem}>"),
            Self::Map(k, v) => format!("MapCol<{k}, {v}>"),
        }
    }

    fn imports(&self, out: &mut BTreeSet<&'static str>) {
        match self {
            Self::Str => {
                out.insert("StrCol");
            }
            Self::Fixed(_) => {
                out.insert("FixedStr");
            }
            Self::Scalar(_) | Self::Uuid => {
                out.insert("Col");
            }
            Self::Ipv6 => {
                out.insert("Col");
                out.insert("Ipv6Addr");
            }
            Self::Ipv4 => {
                out.insert("Col");
                out.insert("Ipv4Addr");
            }
            Self::DateTime => {
                out.insert("DateTime");
            }
            Self::DateTime64(_) => {
                out.insert("DateTime64");
            }
            Self::U256 => {
                out.insert("UInt256");
            }
            Self::Decimal(..) => {
                out.insert("Decimal");
            }
            Self::Nullable(inner) => {
                out.insert("Nullable");
                inner.imports(out);
            }
            Self::Arr(elem) => {
                out.insert("Arr");
                if elem.contains("FixedOwned") {
                    out.insert("FixedOwned");
                }
                if elem.contains("U256Le") {
                    out.insert("U256Le");
                }
            }
            Self::Map(..) => {
                out.insert("MapCol");
            }
        }
    }
}

fn unwrap<'a>(t: &'a str, wrapper: &str) -> Option<&'a str> {
    t.trim()
        .strip_prefix(wrapper)
        .and_then(|r| r.strip_prefix('('))
        .and_then(|r| r.strip_suffix(')'))
        .map(str::trim)
}

fn split_top(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

fn scalar(base: &str) -> Option<&'static str> {
    Some(match base {
        "Bool" => "bool",
        "UInt8" => "u8",
        "UInt16" => "u16",
        "UInt32" => "u32",
        "UInt64" => "u64",
        "UInt128" => "u128",
        "Int8" => "i8",
        "Int16" => "i16",
        "Int32" => "i32",
        "Int64" => "i64",
        "Float32" => "f32",
        "Float64" => "f64",
        _ => return None,
    })
}

fn base_name(t: &str) -> &str {
    t.split('(').next().unwrap_or(t).trim()
}

fn fixed_size(t: &str) -> usize {
    unwrap(t, "FixedString")
        .and_then(|n| n.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

fn resolve(t: &str) -> Kind {
    let t = unwrap(t, "LowCardinality").unwrap_or(t);
    if let Some(inner) = unwrap(t, "Nullable") {
        return Kind::Nullable(Box::new(resolve(inner)));
    }
    if let Some(inner) = unwrap(t, "Array") {
        let inner = unwrap(inner, "LowCardinality").unwrap_or(inner);
        let elem = if let Some(nested) = unwrap(inner, "Array") {
            format!("Vec<{}>", scalar(base_name(nested)).unwrap_or("String"))
        } else if let Some(nullable) = unwrap(inner, "Nullable") {
            format!("Option<{}>", scalar(base_name(nullable)).unwrap_or("String"))
        } else if base_name(inner) == "FixedString" {
            format!("FixedOwned<{}>", fixed_size(inner))
        } else if base_name(inner) == "UInt256" {
            "U256Le".to_string()
        } else {
            scalar(base_name(inner)).unwrap_or("String").to_string()
        };
        return Kind::Arr(elem);
    }
    if let Some(inner) = unwrap(t, "Map") {
        let parts = split_top(inner);
        let k = scalar(base_name(parts[0])).unwrap_or("String");
        let v = parts
            .get(1)
            .and_then(|v| scalar(base_name(unwrap(v, "LowCardinality").unwrap_or(v))))
            .unwrap_or("String");
        return Kind::Map(k, v);
    }
    let base = base_name(t);
    if let Some(s) = scalar(base) {
        return Kind::Scalar(s);
    }
    match base {
        "DateTime" => Kind::DateTime,
        "DateTime64" => {
            let p = unwrap(t, "DateTime64")
                .and_then(|i| split_top(i).first().and_then(|p| p.parse().ok()))
                .unwrap_or(3);
            Kind::DateTime64(p)
        }
        "UUID" => Kind::Uuid,
        "IPv4" => Kind::Ipv4,
        "IPv6" => Kind::Ipv6,
        "UInt256" => Kind::U256,
        "FixedString" => Kind::Fixed(fixed_size(t)),
        "Decimal" | "Decimal32" | "Decimal64" | "Decimal128" | "Decimal256" => {
            let inner = unwrap(t, base).unwrap_or("");
            let parts = split_top(inner);
            let (p, s) = if parts.len() == 2 {
                (parts[0].parse().unwrap_or(18), parts[1].parse().unwrap_or(0))
            } else {
                (18, parts[0].parse().unwrap_or(0))
            };
            Kind::Decimal(p, s)
        }
        _ => Kind::Str,
    }
}

enum Source {
    Str(&'static str),
    Num(&'static str),
    String(&'static str),
    NullableIp,
    Opt(&'static str),
    Cv(usize),
    Labels,
}

fn meta_source(column: &str) -> Option<Source> {
    Some(match column {
        "meta_client_name" => Source::Str("m.client_name()"),
        "meta_client_id" => Source::Str("m.client_id()"),
        "meta_client_version" => Source::Str("m.client_version()"),
        "meta_client_implementation" => Source::Str("m.client_implementation()"),
        "meta_client_os" => Source::Str("m.client_os()"),
        "meta_client_clock_drift" => Source::Opt("m.client_clock_drift_ms()"),
        "meta_client_module_name" => Source::String("m.client_module_name()"),
        "meta_client_ip" => Source::NullableIp,
        "meta_client_geo_city" => Source::Str("m.geo_city()"),
        "meta_client_geo_country" => Source::Str("m.geo_country()"),
        "meta_client_geo_country_code" => Source::Str("m.geo_country_code()"),
        "meta_client_geo_continent_code" => Source::Str("m.geo_continent_code()"),
        "meta_client_geo_longitude" => Source::Num("m.geo_longitude()"),
        "meta_client_geo_latitude" => Source::Num("m.geo_latitude()"),
        "meta_client_geo_autonomous_system_number" => Source::Num("m.geo_asn()"),
        "meta_client_geo_autonomous_system_organization" => Source::Str("m.geo_aso()"),
        "meta_network_id" => Source::Num("m.network_id()"),
        "meta_network_name" => Source::Str("m.network_name()"),
        "meta_consensus_implementation" => Source::Str("m.consensus_implementation()"),
        "meta_consensus_version" => Source::Cv(0),
        "meta_consensus_version_major" => Source::Cv(1),
        "meta_consensus_version_minor" => Source::Cv(2),
        "meta_consensus_version_patch" => Source::Cv(3),
        "meta_execution_implementation" => Source::Str("m.execution_implementation()"),
        "meta_execution_version" => Source::Str("m.execution_version()"),
        "meta_execution_version_major" => Source::Str("m.execution_version_major()"),
        "meta_execution_version_minor" => Source::Str("m.execution_version_minor()"),
        "meta_execution_version_patch" => Source::Str("m.execution_version_patch()"),
        "meta_execution_fork_id_hash" => Source::Str("m.execution_fork_id_hash()"),
        "meta_execution_fork_id_next" => Source::Str("m.execution_fork_id_next()"),
        "meta_labels" => Source::Labels,
        _ => return None,
    })
}

fn convert_str(kind: &Kind, expr: &str) -> String {
    match kind {
        Kind::Ipv6 => format!("parse_ipv6({expr})"),
        Kind::Ipv4 => format!("parse_ipv4({expr})"),
        Kind::Uuid => format!("parse_uuid({expr})"),
        Kind::Nullable(inner) => format!("Some({})", convert_str(inner, expr)),
        _ => expr.to_string(),
    }
}

fn convert_num(kind: &Kind, expr: &str) -> String {
    match kind {
        Kind::Scalar(t) => format!("{expr} as {t}"),
        Kind::Nullable(inner) => format!("Some({})", convert_num(inner, expr)),
        _ => expr.to_string(),
    }
}

pub(crate) fn field_name(column: &str) -> String {
    match column {
        "type" | "ref" | "match" | "loop" | "move" | "fn" | "impl" | "mod" | "use" | "where" | "struct"
        | "enum" | "trait" | "let" | "mut" | "pub" | "return" | "static" | "const" | "crate" | "super"
        | "dyn" | "async" | "await" | "box" | "yield" | "in" | "as" | "gen" => format!("r#{column}"),
        _ => column.to_string(),
    }
}

fn generate(table: &str, cols: &[(String, String)], with_metadata: bool) -> String {
    let kinds: Vec<Kind> = cols.iter().map(|(_, t)| resolve(t)).collect();
    let has_meta = with_metadata && cols.iter().any(|(n, _)| n.starts_with("meta_"));
    let mut imports = BTreeSet::new();
    imports.insert("Column");
    imports.insert("Sink");
    for k in &kinds {
        k.imports(&mut imports);
    }
    let mut convert_imports = BTreeSet::new();
    if has_meta {
        imports.insert("Push");
        for ((name, _), kind) in cols.iter().zip(&kinds) {
            match meta_source(name) {
                Some(Source::NullableIp) => {
                    convert_imports.insert("normalize_ip_to_ipv6_nullable");
                }
                Some(Source::Cv(_)) => {
                    convert_imports.insert("parse_consensus_version");
                }
                Some(Source::Str(_) | Source::String(_)) => {
                    let c = convert_str(kind, "x");
                    for f in ["parse_ipv6", "parse_ipv4", "parse_uuid"] {
                        if c.contains(f) {
                            convert_imports.insert(f);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut s = String::new();
    s.push_str("//! Generated by clickhouse-rowgen from the `ClickHouse` schema; do not edit.\n\n");
    let std_net: Vec<&str> = imports
        .iter()
        .copied()
        .filter(|i| *i == "Ipv4Addr" || *i == "Ipv6Addr")
        .collect();
    if !std_net.is_empty() {
        let _ = writeln!(s, "use std::net::{{{}}};\n", std_net.join(", "));
    }
    if has_meta {
        let _ = writeln!(s, "use xatu_proto::xatu::DecoratedEvent;");
    }
    s.push('\n');
    let col_imports: Vec<&str> = imports
        .iter()
        .copied()
        .filter(|i| *i != "Ipv4Addr" && *i != "Ipv6Addr")
        .collect();
    let _ = writeln!(s, "use crate::route::column::{{{}}};", col_imports.join(", "));
    if !convert_imports.is_empty() {
        let v: Vec<&str> = convert_imports.into_iter().collect();
        let _ = writeln!(s, "use crate::route::convert::{{{}}};", v.join(", "));
    }
    if has_meta {
        let _ = writeln!(s, "use crate::route::meta::MetaView;");
    }
    let _ = writeln!(s, "\npub(crate) const TABLE: &str = {table:?};\n");

    s.push_str("#[derive(Default)]\npub(crate) struct Batch {\n");
    for ((name, _), kind) in cols.iter().zip(&kinds) {
        let _ = writeln!(s, "    pub(crate) {}: {},", field_name(name), kind.rust_type());
    }
    s.push_str("    pub(crate) rows: usize,\n}\n\n");

    if has_meta {
        s.push_str("impl Batch {\n");
        s.push_str("    pub(crate) fn append_metadata(&mut self, event: &DecoratedEvent) {\n");
        s.push_str("        let Some(m) = MetaView::new(event) else {\n");
        for (name, _) in cols {
            if name.starts_with("meta_") {
                let _ = writeln!(s, "            self.{}.push_default();", field_name(name));
            }
        }
        s.push_str("            return;\n        };\n");
        if cols
            .iter()
            .any(|(n, _)| matches!(meta_source(n), Some(Source::Cv(_))))
        {
            s.push_str("        let cv = parse_consensus_version(m.consensus_version());\n");
        }
        for ((name, _), kind) in cols.iter().zip(&kinds) {
            if !name.starts_with("meta_") {
                continue;
            }
            let f = field_name(name);
            let stmt = match meta_source(name) {
                None => format!("self.{f}.push_default();"),
                Some(Source::Labels) => format!("self.{f}.push(m.labels());"),
                Some(Source::NullableIp) => {
                    format!("self.{f}.push(normalize_ip_to_ipv6_nullable(m.client_ip()));")
                }
                Some(Source::Cv(i)) => {
                    let field = ["0", "1", "2", "3"][i];
                    format!("self.{f}.push({});", convert_str(kind, &format!("cv.{field}")))
                }
                Some(Source::Str(expr) | Source::String(expr)) => {
                    format!("self.{f}.push({});", convert_str(kind, expr))
                }
                Some(Source::Num(expr)) => {
                    format!("self.{f}.push({});", convert_num(kind, expr))
                }
                Some(Source::Opt(expr)) => format!("self.{f}.push({expr});"),
            };
            let _ = writeln!(s, "        {stmt}");
        }
        s.push_str("    }\n}\n\n");
    }

    s.push_str("impl crate::route::GeneratedBatch for Batch {\n");
    s.push_str("    const TABLE: &'static str = TABLE;\n");
    s.push_str("    const COLUMNS: &'static [&'static str] = &[\n");
    for (name, _) in cols {
        let _ = writeln!(s, "        {name:?},");
    }
    s.push_str("    ];\n\n");
    s.push_str("    fn rows(&self) -> usize {\n        self.rows\n    }\n\n");
    s.push_str("    fn input<S: Sink>(&self, mut b: S) -> anyhow::Result<S> {\n");
    for (name, _) in cols {
        let _ = writeln!(
            s,
            "        self.{}.encode_into(&mut b, {name:?})?;",
            field_name(name)
        );
    }
    s.push_str("        Ok(b)\n    }\n\n");
    s.push_str("    #[cfg(test)]\n    fn snapshot(&self) -> Vec<crate::route::snapshot::Row> {\n");
    s.push_str("        use crate::route::snapshot::Snap;\n");
    s.push_str("        (0..self.rows)\n            .map(|i| {\n                let mut r = crate::route::snapshot::Row::new();\n");
    for (name, _) in cols {
        let _ = writeln!(
            s,
            "                r.insert({name:?}.into(), self.{}.snap(i));",
            field_name(name)
        );
    }
    s.push_str("                r\n            })\n            .collect()\n    }\n}\n");
    s
}

async fn load_schema(args: &Args) -> Result<Vec<ColumnRow>> {
    if let Some(path) = &args.schema_cache
        && path.exists()
    {
        let raw = std::fs::read_to_string(path)?;
        return Ok(serde_json::from_str(&raw)?);
    }
    let client = clickhouse::Client::default()
        .with_url(&args.url)
        .with_user(&args.user)
        .with_password(&args.password);
    let rows = client
        .query(
            "SELECT table, name, type FROM system.columns \
             WHERE database = ? AND table LIKE '%\\_local' \
             AND default_kind NOT IN ('MATERIALIZED', 'ALIAS') \
             ORDER BY table, position",
        )
        .bind(&args.database)
        .fetch_all::<ColumnRow>()
        .await
        .context("querying system.columns")?;
    if let Some(path) = &args.schema_cache {
        std::fs::write(path, serde_json::to_string(&rows)?)?;
    }
    Ok(rows)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    let rows = load_schema(&args).await?;
    let spec = spec::load(&args.spec)?;
    let pool = prost_reflect::DescriptorPool::decode(xatu_proto::FILE_DESCRIPTOR_SET)
        .context("decoding descriptor set")?;

    let mut tables: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for row in rows {
        let Some(logical) = row.table.strip_suffix("_local") else {
            continue;
        };
        if !PREFIXES.iter().any(|p| logical.starts_with(p)) || EXCLUDED_TABLES.contains(&logical) {
            continue;
        }
        if tables.last().is_none_or(|(t, _)| t != logical) {
            tables.push((logical.to_string(), Vec::new()));
        }
        if let Some((_, cols)) = tables.last_mut() {
            cols.push((row.name, row.ch_type));
        }
    }
    if tables.is_empty() {
        bail!("no tables matched in database {}", args.database);
    }
    for name in spec.tables.keys() {
        if !tables.iter().any(|(t, _)| t == name) {
            bail!("spec table {name} is not in the schema");
        }
    }

    let mut outputs = Vec::new();
    let mut generated_routes = Vec::new();
    let mut errors = Vec::new();
    let mut totals = flatten::Stats::default();
    let mut custom_columns = 0usize;
    let mut custom_tables = Vec::new();
    for (table, cols) in &tables {
        let with_metadata = !NO_METADATA_PREFIXES.iter().any(|p| table.starts_with(p));
        let mut src = generate(table, cols, with_metadata);
        let Some(ts) = spec.tables.get(table) else {
            errors.push(format!("{table}: missing from spec"));
            continue;
        };
        if ts.custom {
            custom_columns += cols.len();
            custom_tables.push(table.clone());
        } else {
            let kinds: Vec<Kind> = cols.iter().map(|(_, t)| resolve(t)).collect();
            let has_metadata = with_metadata && cols.iter().any(|(n, _)| n.starts_with("meta_"));
            let t = flatten::Table {
                name: table,
                columns: cols,
                kinds: &kinds,
                has_metadata,
            };
            match flatten::generate(&pool, &spec, ts, &t) {
                Ok((code, stats)) => {
                    src.push_str(&code);
                    generated_routes.push(table.clone());
                    totals.convention += stats.convention;
                    totals.metadata += stats.metadata;
                    totals.declared += stats.declared;
                    writeln!(
                        out,
                        "{table}\tconvention={}\tmetadata={}\tdeclared={}\truntime=1",
                        stats.convention, stats.metadata, stats.declared
                    )?;
                }
                Err(e) if args.lenient => {
                    writeln!(err, "skipped: {e:#}")?;
                    custom_columns += cols.len();
                    custom_tables.push(table.clone());
                }
                Err(e) => errors.push(format!("{e:#}")),
            }
        }
        outputs.push((table.clone(), src));
    }
    if !errors.is_empty() {
        for e in &errors {
            writeln!(err, "error: {e}")?;
        }
        bail!("{} tables failed to generate", errors.len());
    }

    if args.out.exists() {
        std::fs::remove_dir_all(&args.out)?;
    }
    std::fs::create_dir_all(&args.out)?;
    let mut module = String::from(
        "//! Generated by clickhouse-rowgen from the `ClickHouse` schema, the proto descriptors and\n\
         //! `routes.yaml`; do not edit.\n\n\
         #![allow(\n    \
             clippy::map_unwrap_or,\n    \
             clippy::unnecessary_cast,\n    \
             clippy::cast_lossless,\n    \
             clippy::manual_is_variant_and,\n    \
             clippy::obfuscated_if_else,\n    \
             clippy::redundant_closure,\n    \
             clippy::unnecessary_lazy_evaluations,\n    \
             clippy::wildcard_imports,\n    \
             clippy::struct_field_names,\n    \
             deprecated,\n    \
             reason = \"generated fields follow the table columns, getter chains apply null-safe accessors and type \
             conversions uniformly, and they still read deprecated fields the schema stores\"\n\
         )]\n\n",
    );
    for (table, src) in &outputs {
        std::fs::write(args.out.join(format!("{table}.rs")), src)?;
        let _ = writeln!(module, "pub(crate) mod {table};");
    }
    module.push_str("\npub(crate) fn routes() -> Vec<Box<dyn crate::route::Route>> {\n    vec![\n");
    for table in &generated_routes {
        let _ = writeln!(module, "        {table}::route(),");
    }
    module.push_str("    ]\n}\n");
    std::fs::write(args.out.join("mod.rs"), module)?;
    let mut files: Vec<PathBuf> = outputs
        .iter()
        .map(|(t, _)| args.out.join(format!("{t}.rs")))
        .collect();
    files.push(args.out.join("mod.rs"));
    let status = std::process::Command::new("rustfmt")
        .args(["--edition", "2024"])
        .args(&files)
        .status()
        .context("running rustfmt")?;
    if !status.success() {
        bail!("rustfmt failed on generated files");
    }
    writeln!(
        out,
        "TOTAL\ttables={}\tgenerated={}\tcustom={}\tconvention={}\tmetadata={}\tdeclared={}\truntime={}\thand_written_columns={}",
        tables.len(),
        generated_routes.len(),
        custom_tables.len(),
        totals.convention,
        totals.metadata,
        totals.declared,
        generated_routes.len(),
        custom_columns
    )?;
    writeln!(out, "CUSTOM\t{}", custom_tables.join(","))?;
    Ok(())
}

use std::{collections::BTreeMap, fmt::Write as _, io::Write as _, sync::OnceLock};

use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde::Serialize;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    level_filters::LevelFilter,
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use tracing_subscriber::{
    EnvFilter, Layer,
    fmt::{FmtContext, FormatEvent, FormatFields, format::Writer},
    layer::{self, Filter, SubscriberExt},
    registry::LookupSpan,
    util::SubscriberInitExt,
};

#[doc(hidden)]
pub use tracing as __tracing;

/// Target of the spans [`log_context!`](crate::log_context) creates. They only carry log
/// fields: they pass every level filter and are never exported as OpenTelemetry spans.
pub const CONTEXT_TARGET: &str = "xatu_log";

/// Go's `log.WithField(..)`/`WithFields(..)` logger context: returns a span whose
/// fields are added to every line logged inside it, at any log level. Fields of
/// enclosing spans come first and the event's own fields win. Enter it with
/// `.in_scope(|| ..)` or attach it to a future with `tracing::Instrument::instrument`;
/// tasks spawned with `.in_current_span()` keep it. Unlike a plain `tracing` span from
/// a `xatu*` crate (whose fields are merged too), it never becomes an OpenTelemetry span.
///
/// ```ignore
/// let log = xatu_common::log_context!(module = "batch_builder", peer = %id);
/// log.in_scope(|| tracing::info!("Stopping"));
/// ```
#[macro_export]
macro_rules! log_context {
    ($($fields:tt)*) => {
        $crate::logging::__tracing::info_span!(target: "xatu_log", "log_context", $($fields)*)
    };
}

const LIST_MARKER: char = '\u{1e}';

/// A list field value, logged the way logrus logs a Go slice: a JSON array in JSON
/// mode and `[a b]` in text mode. Pass the result as a field value:
/// `tracing::info!(peers = logging::list(&names), "Connected")`.
pub fn list<T: Serialize>(items: &[T]) -> tracing::field::DisplayValue<List> {
    tracing::field::display(List(
        items
            .iter()
            .map(|i| serde_json::to_value(i).unwrap_or(serde_json::Value::Null))
            .collect(),
    ))
}

/// See [`list`].
pub struct List(Vec<serde_json::Value>);

impl std::fmt::Display for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_char(LIST_MARKER)?;
        f.write_str(&serde_json::to_string(&self.0).map_err(|_| std::fmt::Error)?)
    }
}

#[derive(Debug, Clone, Default, clap::Args)]
pub struct Flags {
    #[arg(
        long = "log-level",
        global = true,
        help = "Log level (debug, info, warn, error, fatal, panic)"
    )]
    pub level: Option<String>,
    #[arg(long = "log-format", global = true, help = "Log format (text, json)")]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    Json,
}

static FORMAT: OnceLock<Format> = OnceLock::new();

const NOISY_CRATES: &str = "h2=warn,hyper=warn,hyper_util=warn,tower=warn,rdkafka=off,librdkafka=off,reqwest=warn,tonic=warn,opentelemetry=warn,tokio_postgres=info,maxminddb=info,discv5=error,libp2p_swarm=warn";

/// Initialises the global subscriber with logrus-compatible output on stderr,
/// matching the Go implementation: JSON by default, the CLI flags win over the
/// config file values, and an invalid level is fatal.
pub fn init(flags: &Flags, config_level: &str, config_format: &str) {
    let level = flags
        .level
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or(if config_level.is_empty() {
            "info"
        } else {
            config_level
        })
        .to_lowercase();
    let Some(filter_level) = parse_level(&level) else {
        fatal(&format!(
            "invalid logging level: not a valid logrus Level: {level:?}"
        ));
    };
    let format =
        match flags
            .format
            .as_deref()
            .filter(|f| !f.is_empty())
            .unwrap_or(if config_format.is_empty() {
                "json"
            } else {
                config_format
            }) {
            "json" => Format::Json,
            _ => Format::Text,
        };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("{filter_level},{NOISY_CRATES}")));
    let fmt = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .event_format(Logrus { format })
        .and_then(SpanFields)
        .with_filter(LogFilter(filter));
    let installed = tracing_subscriber::registry()
        .with(crate::observability::layer())
        .with(fmt)
        .try_init()
        .is_ok();
    if installed {
        let _ = FORMAT.set(format);
        tracing::info!(level = logrus_level_name(&level), "Logger initialized");
    }
}

/// Writes a fatal-level line in the active format (text before `init`, as logrus
/// does before the formatter is configured) and exits with status 1.
pub fn fatal(message: &str) -> ! {
    fatal_with(message, &[])
}

/// [`fatal`] with fields, as Go's `log.WithField(k, v).Fatal(..)`.
pub fn fatal_with(message: &str, fields: &[(&str, serde_json::Value)]) -> ! {
    let format = FORMAT.get().copied().unwrap_or(Format::Text);
    let fields = fields
        .iter()
        .map(|(k, v)| ((*k).to_string(), Value::from_json(v)))
        .collect();
    let line = render(format, &timestamp(), "fatal", message, &fields);
    let _ = std::io::stderr().write_all(line.as_bytes());
    std::process::exit(1)
}

fn parse_level(level: &str) -> Option<&'static str> {
    Some(match level {
        "panic" | "fatal" | "error" => "error",
        "warn" | "warning" => "warn",
        "info" => "info",
        "debug" => "debug",
        "trace" => "trace",
        _ => return None,
    })
}

fn logrus_level_name(level: &str) -> &'static str {
    match level {
        "panic" => "panic",
        "fatal" => "fatal",
        "error" => "error",
        "warn" | "warning" => "warning",
        "debug" => "debug",
        "trace" => "trace",
        _ => "info",
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Str(String),
    I64(i64),
    U64(u64),
    F64(f64),
    Bool(bool),
    List(Vec<Value>),
    Raw(serde_json::Value),
}

impl Value {
    fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::String(s) => Value::Str(s.clone()),
            serde_json::Value::Bool(b) => Value::Bool(*b),
            serde_json::Value::Number(n) => n
                .as_u64()
                .map(Value::U64)
                .or_else(|| n.as_i64().map(Value::I64))
                .or_else(|| n.as_f64().map(Value::F64))
                .unwrap_or_else(|| Value::Raw(v.clone())),
            serde_json::Value::Array(items) => Value::List(items.iter().map(Value::from_json).collect()),
            other => Value::Raw(other.clone()),
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::I64(v) => v.to_string(),
            Value::U64(v) => v.to_string(),
            Value::F64(v) => crate::metrics::format_float(*v),
            Value::Bool(v) => v.to_string(),
            Value::List(items) => {
                let items: Vec<String> = items.iter().map(Value::text).collect();
                format!("[{}]", items.join(" "))
            }
            Value::Raw(serde_json::Value::Null) => "<nil>".into(),
            Value::Raw(v) => v.to_string(),
        }
    }

    fn json(&self) -> String {
        match self {
            Value::Str(s) => serde_json::Value::String(s.clone()).to_string(),
            Value::I64(v) => v.to_string(),
            Value::U64(v) => v.to_string(),
            Value::F64(v) => json_float(*v),
            Value::Bool(v) => v.to_string(),
            Value::List(items) => {
                let items: Vec<String> = items.iter().map(Value::json).collect();
                format!("[{}]", items.join(","))
            }
            Value::Raw(v) => v.to_string(),
        }
    }
}

// Go's `encoding/json` float64 format: shortest digits, exponent form only below 1e-6 or from 1e21, without
// zero-padded exponents.
fn json_float(v: f64) -> String {
    if !v.is_finite() {
        return "null".into();
    }
    let abs = v.abs();
    if abs != 0.0 && !(1e-6..1e21).contains(&abs) {
        let sci = format!("{v:e}");
        if let Some((mantissa, exp)) = sci.split_once('e') {
            return match exp.strip_prefix('-') {
                Some(exp) => format!("{mantissa}e-{exp}"),
                None => format!("{mantissa}e+{exp}"),
            };
        }
    }
    v.to_string()
}

#[derive(Default)]
struct Fields {
    message: String,
    fields: BTreeMap<String, Value>,
}

impl Fields {
    fn insert(&mut self, field: &Field, value: Value) {
        let name = field.name();
        if name == "message" {
            self.message = value.text();
        } else if !name.starts_with("log.") && !name.starts_with("otel.") {
            self.fields.insert(name.to_string(), value);
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.insert(field, Value::Str(value.to_string()));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.insert(field, Value::I64(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.insert(field, Value::U64(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.insert(field, Value::F64(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.insert(field, Value::Bool(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.insert(field, Value::Str(value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let text = format!("{value:?}");
        let value = text
            .strip_prefix(LIST_MARKER)
            .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
            .map_or(Value::Str(text.clone()), |list| Value::from_json(&list));
        self.insert(field, value);
    }
}

thread_local! {
    static THREAD_FIELDS: std::cell::RefCell<BTreeMap<String, Value>> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// Adds `key = value` to every line logged from the current thread, below the
/// fields of the event and its spans. `xatu run` sets `service` on the threads
/// of each service's runtime, as Go passes each service a logger with that field.
pub fn set_thread_field(key: &str, value: &str) {
    THREAD_FIELDS.with(|f| {
        f.borrow_mut()
            .insert(key.to_string(), Value::Str(value.to_string()));
    });
}

struct SpanFieldMap(BTreeMap<String, Value>);

struct SpanFields;

impl<S> Layer<S> for SpanFields
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: layer::Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(SpanFieldMap(fields.fields));
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: layer::Context<'_, S>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(span) = ctx.span(id)
            && let Some(map) = span.extensions_mut().get_mut::<SpanFieldMap>()
        {
            map.0.extend(fields.fields);
        }
    }
}

struct LogFilter(EnvFilter);

fn log_context(meta: &Metadata<'_>) -> bool {
    meta.is_span() && meta.target() == CONTEXT_TARGET
}

impl<S> Filter<S> for LogFilter
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn enabled(&self, meta: &Metadata<'_>, cx: &layer::Context<'_, S>) -> bool {
        log_context(meta) || Filter::<S>::enabled(&self.0, meta, cx)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if log_context(meta) {
            Interest::always()
        } else {
            Filter::<S>::callsite_enabled(&self.0, meta)
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Filter::<S>::max_level_hint(&self.0).map(|level| level.max(LevelFilter::INFO))
    }

    fn event_enabled(&self, event: &Event<'_>, cx: &layer::Context<'_, S>) -> bool {
        Filter::<S>::event_enabled(&self.0, event, cx)
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: layer::Context<'_, S>) {
        Filter::<S>::on_new_span(&self.0, attrs, id, ctx);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: layer::Context<'_, S>) {
        Filter::<S>::on_record(&self.0, id, values, ctx);
    }

    fn on_enter(&self, id: &Id, ctx: layer::Context<'_, S>) {
        Filter::<S>::on_enter(&self.0, id, ctx);
    }

    fn on_exit(&self, id: &Id, ctx: layer::Context<'_, S>) {
        Filter::<S>::on_exit(&self.0, id, ctx);
    }

    fn on_close(&self, id: Id, ctx: layer::Context<'_, S>) {
        Filter::<S>::on_close(&self.0, id, ctx);
    }
}

struct Logrus {
    format: Format,
}

impl<S, N> FormatEvent<S, N> for Logrus
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let mut fields = Fields::default();
        THREAD_FIELDS.with(|f| {
            fields
                .fields
                .extend(f.borrow().iter().map(|(k, v)| (k.clone(), v.clone())));
        });
        if let Some(scope) = ctx.event_scope() {
            for span in scope.from_root() {
                if let Some(map) = span.extensions().get::<SpanFieldMap>() {
                    fields
                        .fields
                        .extend(map.0.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
            }
        }
        event.record(&mut fields);
        if let Some((trace_id, span_id)) = crate::observability::log_fields() {
            fields.fields.insert("trace_id".into(), Value::Str(trace_id));
            fields.fields.insert("span_id".into(), Value::Str(span_id));
        }
        let level = match *event.metadata().level() {
            Level::ERROR => "error",
            Level::WARN => "warning",
            Level::INFO => "info",
            Level::DEBUG => "debug",
            Level::TRACE => "trace",
        };
        writer.write_str(&render(
            self.format,
            &timestamp(),
            level,
            &fields.message,
            &fields.fields,
        ))
    }
}

fn timestamp() -> String {
    let now = Local::now();
    if now.offset().local_minus_utc() == 0 {
        DateTime::<Utc>::from(now).to_rfc3339_opts(SecondsFormat::Secs, true)
    } else {
        now.to_rfc3339_opts(SecondsFormat::Secs, false)
    }
}

const RESERVED: [&str; 3] = ["time", "msg", "level"];

fn render(
    format: Format,
    time: &str,
    level: &str,
    message: &str,
    fields: &BTreeMap<String, Value>,
) -> String {
    let fields = fields.iter().map(|(k, v)| {
        let key = if RESERVED.contains(&k.as_str()) {
            format!("fields.{k}")
        } else {
            k.clone()
        };
        (key, v)
    });
    match format {
        Format::Json => {
            let mut map: BTreeMap<String, String> = fields.map(|(k, v)| (k, v.json())).collect();
            for (k, v) in [("level", level), ("msg", message), ("time", time)] {
                map.insert(k.into(), Value::Str(v.into()).json());
            }
            let mut line = String::from("{");
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    line.push(',');
                }
                line.push_str(&serde_json::Value::String(k.clone()).to_string());
                line.push(':');
                line.push_str(v);
            }
            line.push('}');
            let mut line = escape_html(&line);
            line.push('\n');
            line
        }
        Format::Text => {
            let mut fields: Vec<(String, &Value)> = fields.collect();
            fields.sort_by(|a, b| a.0.cmp(&b.0));
            let mut line = String::new();
            append(&mut line, "time", time);
            append(&mut line, "level", level);
            if !message.is_empty() {
                append(&mut line, "msg", message);
            }
            for (k, v) in fields {
                append(&mut line, &k, &v.text());
            }
            line.push('\n');
            line
        }
    }
}

fn append(line: &mut String, key: &str, value: &str) {
    if !line.is_empty() {
        line.push(' ');
    }
    line.push_str(key);
    line.push('=');
    if needs_quoting(value) {
        let _ = write!(line, "{}", go_quote(value));
    } else {
        line.push_str(value);
    }
}

fn needs_quoting(text: &str) -> bool {
    !text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | '@' | '^' | '+'))
}

fn go_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_html(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::Instrument;

    use super::*;

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn subscriber(format: Format, level: &str, out: &Capture) -> impl Subscriber + Send + Sync {
        let writer = out.clone();
        tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_writer(move || writer.clone())
                .event_format(Logrus { format })
                .and_then(SpanFields)
                .with_filter(LogFilter(EnvFilter::new(level))),
        )
    }

    fn lines(out: &Capture) -> Vec<String> {
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        let time = regex::Regex::new(r#"time="[^"]+" |,"time":"[^"]+""#).unwrap();
        text.lines().map(|l| time.replace(l, "").into_owned()).collect()
    }

    fn capture(format: Format, level: &str, f: impl FnOnce()) -> Vec<String> {
        let out = Capture::default();
        tracing::subscriber::with_default(subscriber(format, level, &out), f);
        lines(&out)
    }

    #[test]
    fn span_fields_are_merged_outer_first_and_event_fields_win() {
        let lines = capture(Format::Text, "warn", || {
            let outer = crate::log_context!(module = "sentry", peer = "a");
            outer.in_scope(|| {
                crate::log_context!(peer = "b", slot = 7).in_scope(|| {
                    tracing::warn!(slot = 8, "Hello");
                    tracing::info!("filtered out");
                });
            });
            tracing::warn!("outside");
        });
        assert_eq!(
            lines,
            vec![
                "level=warning msg=Hello module=sentry peer=b slot=8",
                "level=warning msg=outside",
            ]
        );
    }

    #[tokio::test]
    async fn spawned_tasks_keep_the_current_context() {
        let out = Capture::default();
        let _guard = tracing::subscriber::set_default(subscriber(Format::Json, "info", &out));
        async {
            tokio::spawn(async { tracing::info!("spawned") }.in_current_span())
                .await
                .unwrap();
        }
        .instrument(crate::log_context!(component = "cannon"))
        .await;
        assert_eq!(
            lines(&out),
            vec![r#"{"component":"cannon","level":"info","msg":"spawned"}"#]
        );
    }

    #[test]
    fn lists_and_floats_render_like_logrus() {
        let names = ["a", "b c"];
        let text = capture(Format::Text, "info", || {
            tracing::info!(
                peers = list(&names),
                empty = list::<u8>(&[]),
                rate = 100.0,
                big = 1e6,
                small = 1e-7,
                "x"
            );
        });
        assert_eq!(
            text,
            vec![r#"level=info msg=x big=1e+06 empty="[]" peers="[a b c]" rate=100 small=1e-07"#]
        );
        let json = capture(Format::Json, "info", || {
            tracing::info!(
                peers = list(&names),
                ids = list(&[1, 2]),
                rate = 100.0,
                big = 1e21,
                small = 1e-7,
                "x"
            );
        });
        assert_eq!(
            json,
            vec![
                r#"{"big":1e+21,"ids":[1,2],"level":"info","msg":"x","peers":["a","b c"],"rate":100,"small":1e-7}"#
            ]
        );
    }

    #[test]
    fn text_matches_logrus() {
        let mut fields = BTreeMap::new();
        fields.insert("location".to_string(), Value::Str("server.yaml".into()));
        fields.insert("error".to_string(), Value::Str("dial tcp: refused".into()));
        fields.insert("count".to_string(), Value::U64(3));
        let line = render(
            Format::Text,
            "2026-12-02T12:01:33Z",
            "warning",
            "Loaded config",
            &fields,
        );
        assert_eq!(
            line,
            "time=\"2026-12-02T12:01:33Z\" level=warning msg=\"Loaded config\" count=3 error=\"dial tcp: refused\" location=server.yaml\n"
        );
    }

    #[test]
    fn json_matches_logrus() {
        let mut fields = BTreeMap::new();
        fields.insert("level".to_string(), Value::Str("info".into()));
        fields.insert("events".to_string(), Value::I64(512));
        fields.insert("html".to_string(), Value::Str("<a&b>".into()));
        let line = render(
            Format::Json,
            "2026-12-02T12:01:33Z",
            "info",
            "Logger initialized",
            &fields,
        );
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["fields.level"], "info");
        assert_eq!(v["level"], "info");
        assert_eq!(v["msg"], "Logger initialized");
        assert_eq!(v["events"], 512);
        assert!(line.contains(r"\u003ca\u0026b\u003e"));
        let keys: Vec<&str> = line.split("\":").filter_map(|s| s.rsplit('"').next()).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
    }
}

use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, io::Write as _, sync::OnceLock};

use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;
use tracing::{
    Event, Instrument, Level, Metadata, Span, Subscriber,
    field::{Field, Visit},
    instrument::Instrumented,
    level_filters::LevelFilter,
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{
    EnvFilter, Layer, Registry,
    filter::{FilterExt, filter_fn},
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

/// A logger context: returns a span whose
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

/// A list field value, logged as a JSON array in JSON
/// mode and `[a b]` in text mode. Pass the result as a field value:
/// `tracing::info!(peers = logging::list(&names), "Connected")`.
pub fn list<T: Serialize>(items: &[T]) -> tracing::field::DisplayValue<List> {
    tracing::field::display(List(Value::Array(
        items
            .iter()
            .map(|i| serde_json::to_value(i).unwrap_or(Value::Null))
            .collect(),
    )))
}

/// See [`list`].
pub struct List(Value);

thread_local! {
    static FORMATTED_LIST: RefCell<Option<(String, Value)>> = const { RefCell::new(None) };
}

impl std::fmt::Display for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = text(&self.0);
        f.write_str(&text)?;
        FORMATTED_LIST.with(|l| *l.borrow_mut() = Some((text, self.0.clone())));
        Ok(())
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

/// Initialises the global subscriber with logrus-compatible output on stderr:
/// JSON by default, the CLI flags win over the config file values, and an
/// invalid level is fatal.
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
            "invalid logging level {level:?}: expected one of panic, fatal, error, warn, info, debug or trace"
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
        .with_filter(log_filter(filter));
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

/// Writes a fatal-level line in the active format (text before `init`) and
/// exits with status 1.
pub fn fatal(message: &str) -> ! {
    let format = FORMAT.get().copied().unwrap_or(Format::Text);
    let line = render(format, &timestamp(), "fatal", message, &BTreeMap::new());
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

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => crate::metrics::format_float(f),
            _ => n.to_string(),
        },
        Value::Array(items) => format!("[{}]", items.iter().map(text).collect::<Vec<_>>().join(" ")),
        Value::Null | Value::Bool(_) | Value::Object(_) => v.to_string(),
    }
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
            self.message = text(&value);
        } else if !name.starts_with("log.") && !name.starts_with("otel.") {
            self.fields.insert(name.to_string(), value);
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.insert(field, Value::from(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.insert(field, Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.insert(field, Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.insert(field, Value::from(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.insert(field, Value::from(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.insert(field, Value::from(value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        FORMATTED_LIST.with(|l| l.borrow_mut().take());
        let formatted = format!("{value:?}");
        let value = match FORMATTED_LIST.with(|l| l.borrow_mut().take()) {
            Some((list_text, list)) if list_text == formatted => list,
            _ => Value::String(formatted),
        };
        self.insert(field, value);
    }
}

thread_local! {
    static THREAD_FIELDS: RefCell<BTreeMap<String, Value>> = const { RefCell::new(BTreeMap::new()) };
}

/// Adds `key = value` to every line logged from the current thread, below the
/// fields of the event and its spans. `xatu run` sets `service` on the threads
/// of each service's runtime.
pub fn set_thread_field(key: &str, value: &str) {
    THREAD_FIELDS.with(|f| {
        f.borrow_mut().insert(key.to_string(), Value::from(value));
    });
}

const SERVICE_SPAN: &str = "service";

struct OnClose {
    _closed: oneshot::Sender<()>,
}

/// The context `xatu run` runs an instance of a service in: a span adding
/// `service = name` to every line logged inside it, below the fields of the
/// event and its other spans, and a future that completes once the span has
/// closed. The span closes once it and every span inside it are dropped, which
/// includes the futures instrumented with them and the [`task_context`] of every
/// task spawned inside it, so the future completes once the instance and all
/// its tasks have ended. Without a subscriber that records spans the future
/// completes at once.
pub fn service_context(name: &str) -> (Span, impl Future<Output = ()> + Send + use<>) {
    let span = tracing::info_span!(target: CONTEXT_TARGET, SERVICE_SPAN, service = name);
    let (on_close, closed) = oneshot::channel();
    span.with_subscriber(|(id, dispatch)| {
        if let Some(span) = dispatch
            .downcast_ref::<Registry>()
            .and_then(|registry| registry.span(id))
        {
            span.extensions_mut().insert(OnClose { _closed: on_close });
        }
    });
    (span, async move {
        let _ = closed.await;
    })
}

/// The span to spawn a task in, with `.instrument(..)` or, for a blocking task,
/// `.in_scope(..)`: inside a [`service_context`] it adds that service's
/// `service` field, and no other field of the caller's spans, to every line the
/// task logs, and keeps the service context open until the task ends. Elsewhere
/// it is [`Span::none`].
pub fn task_context() -> Span {
    Span::current()
        .with_subscriber(|(id, dispatch)| {
            let registry = dispatch.downcast_ref::<Registry>()?;
            let service = registry
                .span(id)?
                .scope()
                .find(|span| span.metadata().target() == CONTEXT_TARGET && span.name() == SERVICE_SPAN)?;
            Some(tracing::info_span!(target: CONTEXT_TARGET, parent: service.id(), "log_context"))
        })
        .flatten()
        .unwrap_or_else(Span::none)
}

/// `future` in the [`task_context`] of the caller, to spawn it with.
pub fn in_task_context<F: Future>(future: F) -> Instrumented<F> {
    future.instrument(task_context())
}

/// `f` in the [`task_context`] of the caller, to spawn it with `spawn_blocking`.
pub fn in_task_context_blocking<F, R>(f: F) -> impl FnOnce() -> R + Send + 'static
where
    F: FnOnce() -> R + Send + 'static,
{
    let context = task_context();
    move || context.in_scope(f)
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

fn log_context(meta: &Metadata<'_>) -> bool {
    meta.is_span() && meta.target() == CONTEXT_TARGET
}

fn log_filter<S>(env: EnvFilter) -> impl Filter<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    // `env` must not register `log_context!` callsites, or its span directives would apply inside them.
    filter_fn(log_context)
        .with_max_level_hint(LevelFilter::INFO)
        .or(filter_fn(|meta| !log_context(meta))
            .with_max_level_hint(LevelFilter::TRACE)
            .and(env))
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
            fields.fields.insert("trace_id".into(), Value::String(trace_id));
            fields.fields.insert("span_id".into(), Value::String(span_id));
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
            let mut map: BTreeMap<String, &Value> = fields.collect();
            let reserved =
                [("level", level), ("msg", message), ("time", time)].map(|(k, v)| (k, Value::from(v)));
            for (k, v) in &reserved {
                map.insert((*k).to_string(), v);
            }
            let mut line = serde_json::to_string(&map).unwrap_or_default();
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
                append(&mut line, &k, &text(v));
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
        let _ = write!(line, "{}", quote(value));
    } else {
        line.push_str(value);
    }
}

fn needs_quoting(text: &str) -> bool {
    !text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/' | '@' | '^' | '+'))
}

fn quote(s: &str) -> String {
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

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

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
                .with_filter(log_filter(EnvFilter::new(level))),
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

    #[tokio::test]
    async fn tasks_spawned_in_a_service_context_carry_only_its_service() {
        let out = Capture::default();
        let _guard = tracing::subscriber::set_default(subscriber(Format::Text, "info", &out));
        let (service, _closed) = service_context("sentry");
        async {
            tracing::info!(service = "own", "event field wins");
            async {
                tracing::info!("inside");
                tokio::spawn(in_task_context(async { tracing::info!("spawned") }))
                    .await
                    .unwrap();
            }
            .instrument(crate::log_context!(module = "sentry"))
            .await;
        }
        .instrument(service)
        .await;
        tokio::spawn(in_task_context(async { tracing::info!("outside") }))
            .await
            .unwrap();
        assert_eq!(
            lines(&out),
            vec![
                r#"level=info msg="event field wins" service=own"#,
                "level=info msg=inside module=sentry service=sentry",
                "level=info msg=spawned service=sentry",
                "level=info msg=outside",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_service_context_closes_once_its_tasks_have_ended() {
        let _guard = tracing::subscriber::set_default(subscriber(Format::Json, "info", &Capture::default()));
        let (service, closed) = service_context("cannon");
        let (finish, finished) = oneshot::channel::<()>();
        service.in_scope(|| {
            tokio::spawn(in_task_context(async {
                let _ = finished.await;
            }))
        });
        drop(service);
        let mut closed = std::pin::pin!(closed);
        assert!(
            tokio::time::timeout(Duration::from_secs(60), &mut closed)
                .await
                .is_err()
        );
        drop(finish);
        tokio::time::timeout(Duration::from_secs(60), closed)
            .await
            .unwrap();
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
                r#"{"big":1e+21,"ids":[1,2],"level":"info","msg":"x","peers":["a","b c"],"rate":100.0,"small":1e-7}"#
            ]
        );
    }

    #[test]
    fn only_list_values_become_arrays() {
        let json = capture(Format::Json, "info", || {
            tracing::info!(peer = %"\u{1e}[1,2]", ids = list(&[1, 2]), "x");
        });
        assert_eq!(
            json,
            vec![r#"{"ids":[1,2],"level":"info","msg":"x","peer":"\u001e[1,2]"}"#]
        );
    }

    #[test]
    fn text_matches_logrus() {
        let mut fields = BTreeMap::new();
        fields.insert("location".to_string(), Value::from("server.yaml"));
        fields.insert("error".to_string(), Value::from("dial tcp: refused"));
        fields.insert("count".to_string(), Value::from(3u64));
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
        fields.insert("level".to_string(), Value::from("info"));
        fields.insert("events".to_string(), Value::from(512i64));
        fields.insert("html".to_string(), Value::from("<a&b>"));
        let line = render(
            Format::Json,
            "2026-12-02T12:01:33Z",
            "info",
            "Logger initialized",
            &fields,
        );
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["fields.level"], "info");
        assert_eq!(v["level"], "info");
        assert_eq!(v["msg"], "Logger initialized");
        assert_eq!(v["events"], 512);
        assert_eq!(v["html"], "<a&b>");
        let keys: Vec<&str> = line.split("\":").filter_map(|s| s.rsplit('"').next()).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
    }
}

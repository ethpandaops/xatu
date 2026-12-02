use std::time::Duration;

use anyhow::{Result, bail};
use clickhouse::Client;

use crate::config::TlsConfig;

const HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub url: String,
    pub database: String,
    pub user: String,
    pub password: String,
}

impl Endpoint {
    /// A client for this endpoint with its database selected.
    pub fn client(&self, tls: &TlsConfig) -> Result<Client> {
        let client = if self.url.starts_with("https://") {
            Client::with_http_client(
                hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                    .pool_idle_timeout(HTTP_POOL_IDLE_TIMEOUT)
                    .build(crate::tls::connector(tls)?),
            )
        } else {
            Client::default()
        };
        Ok(client
            .with_url(&self.url)
            .with_user(&self.user)
            .with_password(&self.password)
            .with_database(&self.database)
            .with_validation(false))
    }
}

/// A client for `dsn`, parsed and connected the same way as the writer's DSN
/// (Go's `clickhouse.ClientOptions`).
pub fn client(dsn: &str) -> Result<Client> {
    let tls = TlsConfig::default();
    parse(dsn, &tls)?.client(&tls)
}

fn is_true(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_decode(s: &str) -> String {
    percent_decode(&s.replace('+', " "))
}

/// Parses the Go consumoor DSN (`clickhouse://user:pass@host:9000/db?secure=true`)
/// the way `pkg/clickhouse/dsn.go` does. The Rust writer speaks `ClickHouse`'s
/// Native format over the HTTP interface, so the native port is mapped to an
/// HTTP port: 9000 to 8123 and 9440 to 8443 (`ClickHouse`'s defaults), or the
/// `http_port` query parameter for any port, which ch-go ignores. Any other
/// native port without `http_port` is an error. `http://` and `https://` DSNs
/// are used as given.
pub fn parse(dsn: &str, tls: &TlsConfig) -> Result<Endpoint> {
    let dsn = dsn.split_once('#').map_or(dsn, |(d, _)| d);
    let dsn = if dsn.contains("://") {
        dsn.to_string()
    } else {
        format!("clickhouse://{dsn}")
    };
    let Some((scheme, rest)) = dsn.split_once("://") else {
        bail!("invalid DSN");
    };
    let scheme = scheme.to_ascii_lowercase();
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (userinfo, host_port) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let params: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (query_decode(k), query_decode(v))
        })
        .collect();
    let param = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map_or("", |(_, v)| v.as_str())
    };

    let native = match scheme.as_str() {
        "clickhouse" | "tcp" | "clickhouses" => true,
        "http" | "https" => false,
        other => bail!("unsupported DSN scheme {other:?} for ch-go backend"),
    };
    let secure = scheme == "clickhouses"
        || scheme == "https"
        || is_true(param("secure"))
        || is_true(param("tls"))
        || tls.enabled;

    let (host, port) = if let Some(stripped) = host_port.strip_prefix('[') {
        let (h, p) = stripped.split_once(']').unwrap_or((stripped, ""));
        (format!("[{h}]"), p)
    } else {
        match host_port.rfind(':') {
            Some(i) => (host_port[..i].to_string(), &host_port[i..]),
            None => (host_port.to_string(), ""),
        }
    };
    let port = port.strip_prefix(':').unwrap_or(port);
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        bail!("parse {dsn:?}: invalid port \":{port}\" after host");
    }
    if host.is_empty() {
        bail!("missing host in DSN");
    }
    if host.contains(',') {
        bail!("multiple hosts are not supported by ch-go backend");
    }
    let http_port = param("http_port");
    if !http_port.bytes().all(|b| b.is_ascii_digit()) {
        bail!("invalid http_port {http_port:?} in DSN");
    }
    let port = match (native, http_port, port) {
        (true, "", "") | (false, _, "") => if secure { "8443" } else { "8123" }.to_string(),
        (true, "", "9000") => "8123".to_string(),
        (true, "", "9440") => "8443".to_string(),
        (true, "", p) => bail!(
            "native port {p} has no known HTTP port: the Rust writer uses ClickHouse's HTTP interface \
             and maps only 9000 to 8123 and 9440 to 8443; set http_port=<port> in the DSN query (ch-go ignores it)"
        ),
        (true, h, _) => h.to_string(),
        (false, _, p) => p.to_string(),
    };

    let mut user = "default".to_string();
    let mut password = String::new();
    if let Some(info) = userinfo {
        let (u, p) = match info.split_once(':') {
            Some((u, p)) => (u, Some(p)),
            None => (info, None),
        };
        if !u.is_empty() {
            user = percent_decode(u);
        }
        if let Some(p) = p {
            password = percent_decode(p);
        }
    }
    if !param("username").is_empty() {
        user = param("username").to_string();
    }
    if !param("password").is_empty() {
        password = param("password").to_string();
    }
    let mut database = percent_decode(path);
    if database.is_empty() {
        database = "default".into();
    }
    if !param("database").is_empty() {
        database = param("database").to_string();
    }
    let proto = if secure { "https" } else { "http" };
    Ok(Endpoint {
        url: format!("{proto}://{host}:{port}"),
        database,
        user,
        password,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_dsn_maps_to_http() {
        let e = parse("clickhouse://u:p%40ss@localhost:9000/xatu", &TlsConfig::default()).unwrap();
        assert_eq!(
            e,
            Endpoint {
                url: "http://localhost:8123".into(),
                database: "xatu".into(),
                user: "u".into(),
                password: "p@ss".into(),
            }
        );
        let e = parse("localhost", &TlsConfig::default()).unwrap();
        assert_eq!(e.url, "http://localhost:8123");
        assert_eq!(e.database, "default");
        let e = parse("clickhouses://h:9440/?database=d", &TlsConfig::default()).unwrap();
        assert_eq!(e.url, "https://h:8443");
        assert_eq!(e.database, "d");
        assert!(parse("ftp://h", &TlsConfig::default()).is_err());
        assert!(parse("clickhouse://a,b:9000", &TlsConfig::default()).is_err());
    }

    #[test]
    fn other_native_ports_need_an_http_port() {
        let tls = TlsConfig::default();
        let err = parse("clickhouse://h:19000/db", &tls).unwrap_err().to_string();
        assert!(err.contains("set http_port=<port>"), "{err}");
        let e = parse("tcp://h:19000/db?http_port=18123", &tls).unwrap();
        assert_eq!(e.url, "http://h:18123");
        let e = parse("clickhouses://h:19440?http_port=18443&database=x", &tls).unwrap();
        assert_eq!((e.url.as_str(), e.database.as_str()), ("https://h:18443", "x"));
        assert_eq!(
            parse("clickhouse://h:abc", &tls).unwrap_err().to_string(),
            "parse \"clickhouse://h:abc\": invalid port \":abc\" after host"
        );
    }

    #[test]
    fn follows_go_url_parsing() {
        let tls = TlsConfig::default();
        let e = parse("ClickHouse://u@[::1]:9000/db/?password=a+b%2Bc#frag", &tls).unwrap();
        assert_eq!(e.url, "http://[::1]:8123");
        assert_eq!(e.database, "db/");
        assert_eq!(e.password, "a b+c");
        let e = parse("h:/", &tls).unwrap();
        assert_eq!(
            (e.url.as_str(), e.database.as_str()),
            ("http://h:8123", "default")
        );
    }
}

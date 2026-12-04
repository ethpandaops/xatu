use anyhow::{Result, bail};

use crate::Client;
use crate::config::TlsConfig;

/// The `ClickHouse` interface a DSN names: the native TCP protocol (`clickhouse://`,
/// `tcp://`, `clickhouses://` and DSNs without a scheme) or HTTP
/// (`http://`, `https://`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Native,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub protocol: Protocol,
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
}

impl Endpoint {
    /// `host:port`, with an IPv6 host in brackets.
    pub fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// The HTTP interface's base URL.
    pub fn url(&self) -> String {
        let proto = if self.secure { "https" } else { "http" };
        format!("{proto}://{}", self.address())
    }
}

/// A client for `dsn`, parsed and connected the same way as the writer's DSN.
pub fn client(dsn: &str) -> Result<Client> {
    let tls = TlsConfig::default();
    Client::new(&parse(dsn, &tls)?, &tls)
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

/// Parses the writer DSN (`clickhouse://user:pass@host:9000/db?secure=true`):
/// native DSNs default to port 9000, or 9440 when the DSN asks for TLS
/// (`clickhouses://`, `secure` or `tls`). `http://` and `https://` DSNs use
/// `ClickHouse`'s HTTP interface on the given port, 8123 or 8443 by default. TLS is on when the DSN asks for it or
/// `tls.enabled` is set.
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

    let protocol = match scheme.as_str() {
        "clickhouse" | "tcp" | "clickhouses" => Protocol::Native,
        "http" | "https" => Protocol::Http,
        other => bail!("unsupported DSN scheme {other:?} for ch-go backend"),
    };
    let dsn_wants_tls =
        scheme == "clickhouses" || scheme == "https" || is_true(param("secure")) || is_true(param("tls"));
    let secure = dsn_wants_tls || tls.enabled;

    let (host, port) = if let Some(stripped) = host_port.strip_prefix('[') {
        let (h, p) = stripped.split_once(']').unwrap_or((stripped, ""));
        (h.to_string(), p)
    } else {
        match host_port.rfind(':') {
            Some(i) => (host_port[..i].to_string(), &host_port[i..]),
            None => (host_port.to_string(), ""),
        }
    };
    let port = port.strip_prefix(':').unwrap_or(port);
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        bail!("invalid port in DSN");
    }
    if host.is_empty() {
        bail!("missing host in DSN");
    }
    if host.contains(',') {
        bail!("multiple hosts are not supported by ch-go backend");
    }
    let port = match (port, protocol) {
        ("", Protocol::Native) => {
            if dsn_wants_tls {
                9440
            } else {
                9000
            }
        }
        ("", Protocol::Http) => {
            if secure {
                8443
            } else {
                8123
            }
        }
        (p, _) => p.parse().map_err(|_| anyhow::anyhow!("invalid port in DSN"))?,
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
    Ok(Endpoint {
        protocol,
        secure,
        host,
        port,
        database,
        user,
        password,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(dsn: &str) -> Endpoint {
        parse(dsn, &TlsConfig::default()).unwrap()
    }

    #[test]
    fn native_dsns_keep_their_port() {
        assert_eq!(
            endpoint("clickhouse://u:p%40ss@localhost:9200/xatu"),
            Endpoint {
                protocol: Protocol::Native,
                secure: false,
                host: "localhost".into(),
                port: 9200,
                database: "xatu".into(),
                user: "u".into(),
                password: "p@ss".into(),
            }
        );
        let e = endpoint("localhost");
        assert_eq!(
            (e.protocol, e.address(), e.database.as_str()),
            (Protocol::Native, "localhost:9000".into(), "default")
        );
        let e = endpoint("clickhouses://h/?database=d");
        assert_eq!((e.secure, e.port, e.database.as_str()), (true, 9440, "d"));
        let e = endpoint("tcp://h:19000/db?secure=true&http_port=18123");
        assert_eq!((e.secure, e.port), (true, 19000));
        assert!(parse("ftp://h", &TlsConfig::default()).is_err());
        assert!(parse("clickhouse://a,b:9000", &TlsConfig::default()).is_err());
    }

    #[test]
    fn tls_config_enables_tls_without_changing_the_default_port() {
        let tls = TlsConfig {
            enabled: true,
            ..TlsConfig::default()
        };
        let e = parse("clickhouse://h/db", &tls).unwrap();
        assert_eq!((e.secure, e.port), (true, 9000));
        let e = parse("http://h/db", &tls).unwrap();
        assert_eq!(e.url(), "https://h:8443");
    }

    #[test]
    fn http_dsns_use_the_http_interface() {
        let e = endpoint("http://h/db");
        assert_eq!(
            (e.protocol, e.url(), e.database.as_str()),
            (Protocol::Http, "http://h:8123".into(), "db")
        );
        assert_eq!(endpoint("https://u:p@h:18443").url(), "https://h:18443");
    }

    #[test]
    fn parses_hosts_paths_and_escapes() {
        let tls = TlsConfig::default();
        let e = parse("ClickHouse://u@[::1]:9000/db/?password=a+b%2Bc#frag", &tls).unwrap();
        assert_eq!((e.host.as_str(), e.address()), ("::1", "[::1]:9000".into()));
        assert_eq!(e.database, "db/");
        assert_eq!(e.password, "a b+c");
        let e = parse("h:/", &tls).unwrap();
        assert_eq!((e.address(), e.database.as_str()), ("h:9000".into(), "default"));
        assert_eq!(
            parse("clickhouse://h:abc", &tls).unwrap_err().to_string(),
            "invalid port in DSN"
        );
    }

    #[test]
    fn invalid_port_errors_leave_out_the_dsn() {
        let tls = TlsConfig::default();
        for dsn in [
            "clickhouse://USERSECRET:PASSSECRET@h:PORTSECRET/PATHSECRET?password=QUERYSECRET",
            "clickhouse://USERSECRET:PASSSECRET/PATHSECRET?password=QUERYSECRET",
            "https://USERSECRET:PASSSECRET@h:99999/PATHSECRET?password=QUERYSECRET",
        ] {
            assert_eq!(
                format!("{:#}", parse(dsn, &tls).unwrap_err()),
                "invalid port in DSN",
                "{dsn}"
            );
        }
    }
}

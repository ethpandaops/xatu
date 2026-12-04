/// Renders a configured URL as `scheme://host[:port]` for errors and logs, without the userinfo,
/// path, query and fragment that can carry credentials and API keys. Text that does not parse as a
/// URL with a host keeps only a host and numeric port from its authority.
pub fn origin(url: &str) -> String {
    if let Ok(parsed) = reqwest::Url::parse(url)
        && let Some(host) = parsed.host_str()
    {
        return match parsed.port() {
            Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
            None => format!("{}://{host}", parsed.scheme()),
        };
    }
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, url),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.rsplit_once(':') {
        Some((_, port)) if !port.bytes().all(|b| b.is_ascii_digit()) => "",
        _ => host_port,
    };
    match scheme {
        Some(scheme) => format!("{scheme}://{host}"),
        None => host.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::origin;

    #[test]
    fn origin_keeps_only_scheme_host_and_port() {
        let cases = [
            (
                "https://USERSECRET:PASSSECRET@rpc.example.com:8545/PATHSECRET?key=QUERYSECRET#FRAGSECRET",
                "https://rpc.example.com:8545",
            ),
            (
                "https://rpc.example.com:443/v3/PATHSECRET",
                "https://rpc.example.com",
            ),
            ("http://[::1]:8545/?k=QUERYSECRET", "http://[::1]:8545"),
            ("redis://:PASSSECRET@cache:6379/0", "redis://cache:6379"),
            ("clickhouse://USERSECRET:PASSSECRET/db", "clickhouse://"),
            ("USERSECRET:PASSSECRET@broker:9092/PATHSECRET", "broker:9092"),
            ("host:6379", "host:6379"),
        ];
        for (url, want) in cases {
            assert_eq!(origin(url), want, "{url}");
        }
    }
}

use std::{path::Path, process::Command, time::Duration};

use serde::Deserialize;
use xatu_common::config;

const SECRET: &str = "p@ss: w#rd \"q\" 'r' {x} ${NOT_A_VAR}\nline two";

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default)]
struct Config {
    password: String,
    quoted_port: String,
    port: u16,
    enabled: bool,
    fallback: String,
    quoted_empty: String,
    #[serde(with = "xatu_common::duration")]
    unquoted_empty: Duration,
    topic: String,
    list: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            password: String::new(),
            quoted_port: String::new(),
            port: 0,
            enabled: false,
            fallback: String::new(),
            quoted_empty: "default".into(),
            unquoted_empty: Duration::from_secs(5),
            topic: String::new(),
            list: Vec::new(),
        }
    }
}

#[test]
fn env_values_are_used_exactly_as_set_and_comments_and_keys_are_not_expanded() {
    if std::env::var_os("XATU_CONFIG_TEST_SECRET").is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "env_values_are_used_exactly_as_set_and_comments_and_keys_are_not_expanded",
            ])
            .env("XATU_CONFIG_TEST_SECRET", SECRET)
            .env("XATU_CONFIG_TEST_PORT", "8080")
            .env("XATU_CONFIG_TEST_ENABLED", "true")
            .env_remove("XATU_CONFIG_TEST_UNSET")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let yaml = "\
# a commented out setting: ${XATU_CONFIG_TEST_UNSET}
password: ${XATU_CONFIG_TEST_SECRET} # rotated from ${XATU_CONFIG_TEST_UNSET}
quoted_port: \"${XATU_CONFIG_TEST_PORT}\"
port: ${XATU_CONFIG_TEST_PORT}
enabled: ${XATU_CONFIG_TEST_ENABLED}
fallback: ${XATU_CONFIG_TEST_UNSET:-null}
quoted_empty: \"${XATU_CONFIG_TEST_UNSET:-}\"
unquoted_empty: ${XATU_CONFIG_TEST_UNSET:-}
topic: xatu-${event-name}
list:
  - '${XATU_CONFIG_TEST_SECRET}'
${XATU_CONFIG_TEST_PORT}: key
";
    let value = config::parse_yaml(yaml, Path::new("test.yaml")).unwrap();
    assert_eq!(value["${XATU_CONFIG_TEST_PORT}"].as_str(), Some("key"));
    let config: Config = config::from_value(value).unwrap();
    assert_eq!(
        config,
        Config {
            password: SECRET.into(),
            quoted_port: "8080".into(),
            port: 8080,
            enabled: true,
            fallback: "null".into(),
            quoted_empty: String::new(),
            unquoted_empty: Duration::from_secs(5),
            topic: "xatu-${event-name}".into(),
            list: vec![SECRET.into()],
        }
    );
}

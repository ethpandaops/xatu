use xatu_forky_backfill::Config;

#[cfg(test)]
fn config(from: Option<&str>, to: Option<&str>) -> Config {
    let yaml = format!(
        "network: mainnet\nstore: {{bucket: forky}}\noutputs: [{{name: out, type: stdout}}]\n{}{}",
        from.map_or_else(String::new, |f| format!("from: \"{f}\"\n")),
        to.map_or_else(String::new, |t| format!("to: \"{t}\"\n")),
    );
    serde_yaml::from_str(&yaml).unwrap()
}

#[test]
fn a_run_needs_an_end_after_its_start() {
    assert!(config(None, Some("2026-12-18T00:00:00Z")).validate().is_ok());
    assert!(
        config(Some("2023-04-01T00:00:00Z"), Some("2026-12-18T00:00:00Z"))
            .validate()
            .is_ok()
    );

    let missing_to = config(Some("2023-04-01T00:00:00Z"), None).validate();
    assert!(missing_to.unwrap_err().to_string().starts_with("to is required"));
    let reversed = config(Some("2026-12-18T00:00:00Z"), Some("2023-04-01T00:00:00Z")).validate();
    assert_eq!(reversed.unwrap_err().to_string(), "from must be before to");
    let equal = config(Some("2026-12-18T00:00:00Z"), Some("2026-12-18T00:00:00Z")).validate();
    assert_eq!(equal.unwrap_err().to_string(), "from must be before to");
}

#[tokio::test]
#[ignore = "needs ClickHouse at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn clickhouse_migrations_are_idempotent() {
    let dsn = std::env::var("XATU_CLICKHOUSE_TEST_DSN")
        .unwrap_or_else(|_| "clickhouse://default@127.0.0.1:9000/default".into());

    xatu_clickhouse::migration::up(&dsn).await.unwrap();
    xatu_clickhouse::migration::up(&dsn).await.unwrap();

    let client = xatu_clickhouse::dsn::client(&dsn, &xatu_clickhouse::config::TlsConfig::default()).unwrap();
    let (version, dirty): (i64, u8) = client
        .fetch_optional("SELECT version, dirty FROM schema_migrations_xatu ORDER BY sequence DESC LIMIT 1")
        .await
        .unwrap()
        .unwrap();
    assert!(
        version > 0,
        "expected applied migration version > 0, got {version}"
    );
    assert_eq!(
        dirty, 0,
        "expected clean migration state (dirty=0), got dirty={dirty}"
    );
}

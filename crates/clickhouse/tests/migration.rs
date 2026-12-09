async fn verify_migrations(dsn: &str, database: &str) -> anyhow::Result<()> {
    let base = dsn.rsplit_once('/').map_or(dsn, |(b, _)| b);
    let test_dsn = format!("{base}/{database}");

    xatu_clickhouse::migration::up(&test_dsn).await?;

    let client = xatu_clickhouse::dsn::client(&test_dsn, &xatu_clickhouse::config::TlsConfig::default())?;
    let first: (i64, u8, u64) = client
        .fetch_optional(
            "SELECT version, dirty, sequence FROM schema_migrations_xatu ORDER BY sequence DESC LIMIT 1",
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("schema_migrations_xatu is empty after first migration"))?;
    anyhow::ensure!(first.0 > 0, "expected migration version > 0, got {}", first.0);
    anyhow::ensure!(first.1 == 0, "expected dirty == 0, got {}", first.1);

    xatu_clickhouse::migration::up(&test_dsn).await?;

    let second: (i64, u8, u64) = client
        .fetch_optional(
            "SELECT version, dirty, sequence FROM schema_migrations_xatu ORDER BY sequence DESC LIMIT 1",
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("schema_migrations_xatu is empty after second migration"))?;
    anyhow::ensure!(
        second == first,
        "re-running migrations modified state: before={first:?}, after={second:?}"
    );

    let dirty_seq = first.2.saturating_add(1);
    client
        .execute(&format!(
            "INSERT INTO schema_migrations_xatu (version, dirty, sequence) VALUES ({}, 1, {dirty_seq})",
            first.0
        ))
        .await?;
    let err = xatu_clickhouse::migration::up(&test_dsn)
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("expected dirty database to reject migration::up"))?;
    anyhow::ensure!(
        err.to_string().contains("Dirty database version"),
        "unexpected error for dirty database: {err}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "needs ClickHouse at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn clickhouse_migrations_apply_cleanly_reapply_as_noop_and_reject_dirty_state() {
    let dsn = std::env::var("XATU_CLICKHOUSE_TEST_DSN")
        .unwrap_or_else(|_| "clickhouse://default@127.0.0.1:9000/default".into());
    let admin = xatu_clickhouse::dsn::client(&dsn, &xatu_clickhouse::config::TlsConfig::default()).unwrap();
    let database = format!("xatu_migrate_test_{}", uuid::Uuid::new_v4().simple());

    let result = verify_migrations(&dsn, &database).await;
    let _ = admin
        .execute(&format!(
            "DROP DATABASE IF EXISTS `{database}` ON CLUSTER '{{cluster}}' SYNC"
        ))
        .await;
    result.unwrap();
}

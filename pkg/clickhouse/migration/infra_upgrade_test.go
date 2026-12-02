package migration_test

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"testing"
	"time"

	"github.com/creasty/defaults"
	"github.com/golang-migrate/migrate/v4"
	"github.com/golang-migrate/migrate/v4/source/iofs"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"

	migrations "github.com/ethpandaops/xatu/deploy/migrations/clickhouse"
	"github.com/ethpandaops/xatu/pkg/clickhouse"
	"github.com/ethpandaops/xatu/pkg/clickhouse/migration"
	routes "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/clickhouse/telemetry"
)

// Opt-in, isolated database on a disposable server only. This exercises the
// actual forward-only migrator and failOnMissingTables startup path, not a
// hand-applied SQL fixture that would hide a migration numbered below the base.
func TestInfraUpgradeFrom42(t *testing.T) {
	addr := os.Getenv("XATU_INFRA_TEST_CLICKHOUSE")
	if addr == "" {
		t.Skip("set XATU_INFRA_TEST_CLICKHOUSE to a disposable server")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	dbname := fmt.Sprintf("infra_upgrade_%d", time.Now().UnixNano())
	db, err := sql.Open("clickhouse", "tcp://"+addr)
	require.NoError(t, err)

	defer db.Close()

	_, err = db.ExecContext(ctx, "CREATE DATABASE "+dbname+" ON CLUSTER '{cluster}'")
	require.NoError(t, err)

	defer func() {
		_, dropErr := db.Exec("DROP DATABASE " + dbname + " ON CLUSTER '{cluster}' SYNC")
		require.NoError(t, dropErr)
	}()

	source, err := iofs.New(migrations.FS, "xatu")
	require.NoError(t, err)
	m, err := migrate.NewWithSourceInstance("iofs", source, "clickhouse://"+addr+"?database="+dbname+"&x-multi-statement=true&x-migrations-table=schema_migrations_xatu")
	require.NoError(t, err)

	defer m.Close()

	require.NoError(t, m.Migrate(42))

	var count uint64
	require.NoError(t, db.QueryRowContext(ctx, "SELECT count() FROM system.tables WHERE database = ? AND name LIKE 'otel_infra_network_%'", dbname).Scan(&count))
	require.Zero(t, count)

	log := logrus.NewEntry(logrus.New())
	config := &clickhouse.Config{DSN: "clickhouse://" + addr + "/" + dbname}
	require.NoError(t, defaults.Set(config))
	require.True(t, config.ShouldFailOnMissingTables())

	all, err := routes.All()
	require.NoError(t, err)
	writer, err := clickhouse.NewWriter(log, config, telemetry.NewMetrics("infra_upgrade", "writer"))
	require.NoError(t, err)
	writer.RegisterBatchFactories(all)
	require.ErrorContains(t, writer.Start(ctx), "missing") // the old schema cannot safely serve the new writer
	require.NoError(t, migration.Up(log, "clickhouse://"+addr+"/"+dbname))

	version, dirty, err := m.Version()
	require.NoError(t, err)
	require.Equal(t, uint(43), version)
	require.False(t, dirty)
	require.NoError(t, db.QueryRowContext(ctx, "SELECT count() FROM system.tables WHERE database = ? AND name LIKE 'otel_infra_network_%'", dbname).Scan(&count))
	require.Equal(t, uint64(4), count)
	require.NoError(t, writer.Start(ctx))
	require.NoError(t, writer.Stop(ctx))
	require.NoError(t, m.Steps(-1))
	require.NoError(t, db.QueryRowContext(ctx, "SELECT count() FROM system.tables WHERE database = ? AND name LIKE 'otel_infra_network_%'", dbname).Scan(&count))
	require.Zero(t, count)
	require.NoError(t, migration.Up(log, "clickhouse://"+addr+"/"+dbname))
	require.NoError(t, migration.Up(log, "clickhouse://"+addr+"/"+dbname)) // idempotent
}

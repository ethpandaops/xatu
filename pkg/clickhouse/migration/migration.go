// Package migration applies the embedded xatu ClickHouse schema.
package migration

import (
	"database/sql"
	"errors"
	"fmt"
	"net"
	"net/url"
	"strings"

	_ "github.com/ClickHouse/clickhouse-go"
	"github.com/golang-migrate/migrate/v4"
	_ "github.com/golang-migrate/migrate/v4/database/clickhouse"
	"github.com/golang-migrate/migrate/v4/source/iofs"
	"github.com/sirupsen/logrus"

	chmigrations "github.com/ethpandaops/xatu/deploy/migrations/clickhouse"
)

const set = "xatu"

// Up creates the database named in dsn on the '{cluster}' cluster if it is
// missing, then applies the embedded xatu migration set to it. dsn uses the
// ClickHouse writer format, such as clickhouse://user:pass@host:9000/mainnet.
// Migration state is kept in schema_migrations_xatu, the same table the
// golang-migrate CLI uses for this set.
func Up(log logrus.FieldLogger, dsn string) error {
	host, query, database, err := parseDSN(dsn)
	if err != nil {
		return err
	}

	if createErr := createDatabase(host, query, database); createErr != nil {
		return createErr
	}

	source, err := iofs.New(chmigrations.FS, set)
	if err != nil {
		return fmt.Errorf("reading embedded %s migrations: %w", set, err)
	}

	query.Set("database", database)
	query.Set("x-multi-statement", "true")
	query.Set("x-migrations-table", "schema_migrations_"+set)

	m, err := migrate.NewWithSourceInstance("iofs", source, (&url.URL{Scheme: "clickhouse", Host: host, RawQuery: query.Encode()}).String())
	if err != nil {
		return fmt.Errorf("connecting to clickhouse database %q: %w", database, err)
	}
	defer m.Close()

	if upErr := m.Up(); upErr != nil && !errors.Is(upErr, migrate.ErrNoChange) {
		return fmt.Errorf("applying %s migrations to %q: %w", set, database, upErr)
	}

	version, _, err := m.Version()
	if err != nil {
		return fmt.Errorf("reading migration version of %q: %w", database, err)
	}

	log.WithFields(logrus.Fields{"database": database, "set": set, "version": version}).
		Info("ClickHouse migrations applied")

	return nil
}

func createDatabase(host string, query url.Values, database string) error {
	db, err := sql.Open("clickhouse", (&url.URL{Scheme: "tcp", Host: host, RawQuery: query.Encode()}).String())
	if err != nil {
		return fmt.Errorf("connecting to clickhouse: %w", err)
	}
	defer db.Close()

	statement := "CREATE DATABASE IF NOT EXISTS `" + strings.ReplaceAll(database, "`", "\\`") + "` ON CLUSTER '{cluster}'" //nolint:gosec // a database name can't be a bound parameter, so it is quoted instead
	if _, err := db.Exec(statement); err != nil {
		return fmt.Errorf("creating clickhouse database %q: %w", database, err)
	}

	return nil
}

func parseDSN(dsn string) (host string, query url.Values, database string, err error) {
	if !strings.Contains(dsn, "://") {
		dsn = "clickhouse://" + dsn
	}

	u, err := url.Parse(dsn)
	if err != nil {
		return "", nil, "", fmt.Errorf("parsing clickhouse dsn: %w", err)
	}

	query = u.Query()

	secure := isTrue(query.Get("secure")) || isTrue(query.Get("tls"))

	switch u.Scheme {
	case "clickhouse", "tcp":
	case "clickhouses":
		secure = true
	default:
		return "", nil, "", fmt.Errorf("unsupported clickhouse dsn scheme %q, migrations need the native protocol", u.Scheme)
	}

	query.Del("tls")

	if secure {
		query.Set("secure", "true")
	}

	if u.User != nil {
		if query.Get("username") == "" && u.User.Username() != "" {
			query.Set("username", u.User.Username())
		}

		if password, ok := u.User.Password(); ok && query.Get("password") == "" {
			query.Set("password", password)
		}
	}

	database = query.Get("database")
	if database == "" {
		database = strings.TrimPrefix(u.Path, "/")
	}

	if database == "" {
		database = "default"
	}

	query.Del("database")

	host = u.Host
	if u.Port() == "" {
		port := "9000"
		if secure {
			port = "9440"
		}

		host = net.JoinHostPort(u.Hostname(), port)
	}

	return host, query, database, nil
}

func isTrue(v string) bool {
	switch strings.ToLower(strings.TrimSpace(v)) {
	case "1", "true", "yes", "on":
		return true
	default:
		return false
	}
}

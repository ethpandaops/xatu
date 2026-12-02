package cmd

import (
	"github.com/spf13/cobra"

	"github.com/ethpandaops/xatu/pkg/clickhouse/migration"
)

var migrateClickHouseDSN string

var migrateCmd = &cobra.Command{
	Use:   "migrate",
	Short: "Applies database migrations.",
}

var migrateClickHouseCmd = &cobra.Command{
	Use:   "clickhouse",
	Short: "Applies the embedded xatu ClickHouse schema to the database named in --dsn.",
	RunE: func(cmd *cobra.Command, args []string) error {
		return migration.Up(getLogger("", ""), migrateClickHouseDSN)
	},
}

func init() {
	migrateClickHouseCmd.Flags().StringVar(&migrateClickHouseDSN, "dsn", "", "ClickHouse DSN, such as clickhouse://default:password@localhost:9000/mainnet")
	_ = migrateClickHouseCmd.MarkFlagRequired("dsn")

	migrateCmd.AddCommand(migrateClickHouseCmd)
	rootCmd.AddCommand(migrateCmd)
}

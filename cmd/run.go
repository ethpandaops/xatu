package cmd

import (
	"github.com/creasty/defaults"
	"github.com/spf13/cobra"

	"github.com/ethpandaops/xatu/pkg/run"
)

var runCfgFile string

var runCmd = &cobra.Command{
	Use:   "run",
	Short: "Runs several xatu services in one process.",
	Long: `Runs the services listed in one config file in one process, all writing
to one ClickHouse database whose schema is applied on start.`,
	Run: func(cmd *cobra.Command, args []string) {
		initCommon()

		config := &run.Config{}
		if err := defaults.Set(config); err != nil {
			log.Fatal(err)
		}

		if err := loadConfigFile(runCfgFile, config); err != nil {
			log.Fatal(err)
		}

		log = getLogger(config.LoggingLevel, "")

		log.WithField("location", runCfgFile).Info("Loaded config")

		if err := run.Run(cmd.Context(), log, config); err != nil {
			log.Fatal(err)
		}

		log.Info("Xatu exited - cya!")
	},
}

func init() {
	rootCmd.AddCommand(runCmd)

	runCmd.Flags().StringVar(&runCfgFile, "config", "xatu.yaml", "config file (default is xatu.yaml)")
}

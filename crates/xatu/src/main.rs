use std::io::Write;

use clap::{Parser, Subcommand};
use xatu_common::{logging, version};

#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(target_os = "linux", not(feature = "heap-profiling")))]
#[expect(
    unsafe_code,
    reason = "jemalloc reads its startup options from this exported C symbol; without background threads an arena whose thread goes idle keeps its freed pages resident"
)]
#[unsafe(export_name = "_rjem_malloc_conf")]
static MALLOC_CONF: &[u8; 23] = b"background_thread:true\0";

#[cfg(all(target_os = "linux", feature = "heap-profiling"))]
#[expect(
    unsafe_code,
    reason = "jemalloc reads its startup options from this exported C symbol; heap profiling stays inactive until pprofAddr activates it"
)]
#[unsafe(export_name = "_rjem_malloc_conf")]
static MALLOC_CONF: &[u8; 51] = b"prof:true,prof_active:false,background_thread:true\0";

#[derive(Debug, Parser)]
#[command(name = "xatu", version = version::RELEASE)]
struct Cli {
    #[command(flatten)]
    log: logging::Flags,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Runs Xatu in Server mode.
    #[cfg(feature = "server")]
    Server(xatu_server::Args),
    /// Runs Xatu in Sentry mode.
    #[cfg(feature = "sentry")]
    Sentry(xatu_sentry::Args),
    /// Runs Xatu in cannon mode.
    #[cfg(feature = "cannon")]
    Cannon(xatu_cannon::Args),
    /// Runs Xatu in Mimicry mode.
    #[cfg(feature = "mimicry")]
    Mimicry(xatu_mimicry::Args),
    /// Runs Xatu in Discovery mode.
    #[cfg(feature = "discovery")]
    Discovery(xatu_discovery::Args),
    /// Runs Xatu in Relay Monitor mode.
    #[cfg(feature = "relay-monitor")]
    RelayMonitor(xatu_relay_monitor::Args),
    /// Runs Xatu in consumoor mode.
    #[cfg(feature = "consumoor")]
    Consumoor(xatu_consumoor::Args),
    /// Runs the consensus layer mimicry processor over Hermes trace events.
    #[cfg(feature = "cl-mimicry")]
    ClMimicry(xatu_cl_mimicry::Args),
    /// Writes Forky's stored fork choice frames to the outputs as fork choice events.
    #[cfg(feature = "forky-backfill")]
    ForkyBackfill(xatu_forky_backfill::Args),
    /// Runs several xatu services in one process.
    Run(xatu_run::Args),
    /// Applies database migrations.
    Migrate {
        #[command(subcommand)]
        target: MigrateTarget,
    },
    /// Prints the version of Xatu.
    Version,
}

#[derive(Debug, Subcommand)]
enum MigrateTarget {
    #[command(about = "Applies the embedded xatu ClickHouse schema to the database named in --dsn.")]
    Clickhouse {
        #[arg(
            long,
            required = true,
            help = "ClickHouse DSN, such as clickhouse://default:password@localhost:9000/mainnet"
        )]
        dsn: String,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    xatu_clickhouse::sink::register();
    let log = cli.log;
    let result = match cli.command {
        #[cfg(feature = "server")]
        Command::Server(args) => xatu_server::run(args, log).await,
        #[cfg(feature = "sentry")]
        Command::Sentry(args) => xatu_sentry::run(args, log).await,
        #[cfg(feature = "cannon")]
        Command::Cannon(args) => xatu_cannon::run(args, log).await,
        #[cfg(feature = "mimicry")]
        Command::Mimicry(args) => xatu_mimicry::run(args, log).await,
        #[cfg(feature = "discovery")]
        Command::Discovery(args) => xatu_discovery::run(args, log).await,
        #[cfg(feature = "relay-monitor")]
        Command::RelayMonitor(args) => xatu_relay_monitor::run(args, log).await,
        #[cfg(feature = "consumoor")]
        Command::Consumoor(args) => xatu_consumoor::run(args, log).await,
        #[cfg(feature = "cl-mimicry")]
        Command::ClMimicry(args) => xatu_cl_mimicry::run(args, log).await,
        #[cfg(feature = "forky-backfill")]
        Command::ForkyBackfill(args) => xatu_forky_backfill::run(args, log).await,
        Command::Run(args) => xatu_run::run(args, log).await,
        Command::Migrate {
            target: MigrateTarget::Clickhouse { dsn },
        } => {
            logging::init(&log, "", "");
            xatu_clickhouse::migration::up(&dsn).await
        }
        Command::Version => {
            writeln!(std::io::stdout(), "{}", version::full_with_platform()).map_err(anyhow::Error::from)
        }
    };
    if let Err(err) = result {
        logging::fatal(&format!("{err:#}"));
    }
}

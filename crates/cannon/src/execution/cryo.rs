use std::{
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
};

use anyhow::{Context, Result, anyhow, bail};
use tokio::{process::Command, sync::Semaphore};

use crate::config::CryoConfig;

pub(crate) struct Runner {
    cfg: CryoConfig,
    rpc: String,
    runs: Option<Semaphore>,
}

pub(crate) struct Collection {
    dir: OutputDir,
    pub(crate) files: Vec<PathBuf>,
}

impl Collection {
    pub(crate) fn close(mut self) -> std::io::Result<()> {
        std::fs::remove_dir_all(std::mem::take(&mut self.dir.0))
    }
}

#[derive(Debug)]
struct ExitError {
    status: ExitStatus,
    output: String,
}

impl std::fmt::Display for ExitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.output.is_empty() {
            write!(f, "{}", self.status)
        } else {
            write!(f, "{}: {}", self.status, self.output)
        }
    }
}

impl std::error::Error for ExitError {}

struct OutputDir(PathBuf);

impl Drop for OutputDir {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

impl Runner {
    pub(crate) fn new(cfg: CryoConfig, rpc: String) -> Self {
        let runs = (cfg.max_concurrent_runs > 0).then(|| {
            Semaphore::new(
                usize::try_from(cfg.max_concurrent_runs)
                    .unwrap_or(usize::MAX)
                    .min(Semaphore::MAX_PERMITS),
            )
        });
        Self { cfg, rpc, runs }
    }

    pub(crate) async fn collect(
        &self,
        dataset: &str,
        from: u64,
        to: u64,
        columns: &[&str],
    ) -> Result<Collection> {
        if to < from {
            bail!("invalid range: to ({to}) < from ({from})");
        }
        let _run = match &self.runs {
            Some(runs) => Some(runs.acquire().await?),
            None => None,
        };
        create_output_dir(Path::new(&self.cfg.output_dir)).context("failed to create cryo output dir")?;
        let dir = OutputDir(
            temp_dir(
                Path::new(&self.cfg.output_dir),
                &format!("{dataset}-{from}-{to}-"),
            )
            .context("failed to create cryo temp dir")?,
        );

        let mut args: Vec<String> = vec![
            dataset.to_string(),
            "--blocks".into(),
            format!("{from}:{}", to + 1),
            "--output-dir".into(),
            dir.0.to_string_lossy().into_owned(),
            "--no-report".into(),
            "--overwrite".into(),
            "--hex".into(),
        ];
        let compression: Vec<&str> = self.cfg.compression.split_whitespace().collect();
        if !compression.is_empty() {
            args.push("--compression".into());
            args.extend(compression.iter().map(|s| (*s).to_string()));
        }
        for (flag, value) in [
            ("--requests-per-second", self.cfg.requests_per_second),
            ("--max-concurrent-chunks", self.cfg.max_concurrent_chunks),
            ("--max-concurrent-requests", self.cfg.max_concurrent_requests),
        ] {
            if value > 0 {
                args.push(flag.into());
                args.push(value.to_string());
            }
        }
        if !columns.is_empty() {
            args.push("--columns".into());
            args.extend(columns.iter().map(|c| (*c).to_string()));
        }

        tracing::debug!(module = "cryo", dataset, from, to, "Running cryo");
        let run = Command::new(&self.cfg.binary_path)
            .args(&args)
            .env("ETH_RPC_URL", &self.rpc)
            .env("MESC_MODE", "DISABLED")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(self.cfg.timeout, run)
            .await
            .map_err(|_| {
                anyhow!(
                    "cryo {dataset} [{from}:{to}] did not finish within {}",
                    xatu_common::duration::format(self.cfg.timeout)
                )
            })?
            .with_context(|| {
                format!(
                    "failed to start cryo {} for {dataset} [{from}:{to}]",
                    self.cfg.binary_path
                )
            })?;
        if !output.status.success() {
            let error = ExitError {
                status: output.status,
                output: redact_rpc(&combined_output(&output.stdout, &output.stderr), &self.rpc),
            };
            return Err(anyhow::Error::new(error).context(format!("cryo {dataset} [{from}:{to}] failed")));
        }

        let files = parquet_files(&dir.0)?;
        Ok(Collection { dir, files })
    }
}

fn create_output_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o750);
    builder.create(dir)
}

fn temp_dir(parent: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    loop {
        let suffix = uuid::Uuid::new_v4().as_u128() % 10_000_000_000;
        let dir = parent.join(format!("{prefix}{suffix}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn parquet_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| anyhow!("failed to glob cryo output: {e}"))? {
        let path = entry
            .map_err(|e| anyhow!("failed to glob cryo output: {e}"))?
            .path();
        if path.extension().is_some_and(|ext| ext == "parquet") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

// cryo reports failures on stdout, so stdout comes first.
fn combined_output(stdout: &[u8], stderr: &[u8]) -> String {
    let out = String::from_utf8_lossy(stdout).trim().to_string();
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    match (out.is_empty(), err.is_empty()) {
        (false, false) => format!("{out}; stderr: {err}"),
        (_, false) => err,
        _ => out,
    }
}

// cryo echoes its RPC URL, credentials, path and query included.
fn redact_rpc(s: &str, rpc: &str) -> String {
    let mut out = s.replace(rpc, &xatu_common::redact::origin(rpc));
    if let Ok(url) = reqwest::Url::parse(rpc) {
        let secrets = [
            percent_decode(url.username()),
            url.password().map_or_else(String::new, percent_decode),
            url.path().trim_start_matches('/').to_string(),
            url.query().unwrap_or_default().to_string(),
        ];
        for secret in secrets.iter().filter(|s| !s.is_empty()) {
            out = out.replace(secret.as_str(), "xxxxx");
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(s.get(i + 1..i + 3).unwrap_or_default(), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_run_past_the_timeout_fails() {
        let dir = std::env::temp_dir().join(format!("xatu-cryo-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cryo = dir.join("cryo");
        std::fs::write(&cryo, "#!/bin/sh\nsleep 5\n").unwrap();
        std::fs::set_permissions(&cryo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let runner = Runner::new(
            CryoConfig {
                binary_path: cryo.to_string_lossy().into_owned(),
                output_dir: dir.join("out").to_string_lossy().into_owned(),
                timeout: std::time::Duration::from_secs(1),
                ..CryoConfig::default()
            },
            "http://127.0.0.1:1".into(),
        );

        let err = runner
            .collect("blocks", 5, 6, &[])
            .await
            .err()
            .map(|e| e.to_string());

        assert_eq!(err.as_deref(), Some("cryo blocks [5:6] did not finish within 1s"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn failures_leave_out_the_rpc_credentials() {
        let dir = std::env::temp_dir().join(format!("xatu-cryo-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cryo = dir.join("cryo");
        std::fs::write(
            &cryo,
            "#!/bin/sh\necho \"- source: $ETH_RPC_URL\"\necho 'GET https://rpc.example.com/v3/PATHSECRET?key=QUERYSECRET: auth P4SS!SECRET for USERSECRET' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&cryo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let runner = Runner::new(
            CryoConfig {
                binary_path: cryo.to_string_lossy().into_owned(),
                output_dir: dir.join("out").to_string_lossy().into_owned(),
                ..CryoConfig::default()
            },
            "https://USERSECRET:P4SS%21SECRET@rpc.example.com/v3/PATHSECRET?key=QUERYSECRET".into(),
        );
        let err = runner.collect("blocks", 5, 6, &[]).await.err().unwrap();
        assert_eq!(err.to_string(), "cryo blocks [5:6] failed");
        assert_eq!(
            err.downcast_ref::<ExitError>().unwrap().output,
            "- source: https://rpc.example.com; stderr: GET https://rpc.example.com/xxxxx?xxxxx: auth xxxxx for xxxxx"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(redact_rpc("plain", "http://127.0.0.1:8545"), "plain");
    }

    #[test]
    fn combines_stdout_then_stderr() {
        assert_eq!(combined_output(b" out \n", b""), "out");
        assert_eq!(combined_output(b"", b" err "), "err");
        assert_eq!(combined_output(b"out", b"err"), "out; stderr: err");
    }

    struct Fixture {
        dir: PathBuf,
        runner: Runner,
    }

    impl Fixture {
        fn new(script: Option<&str>) -> Self {
            let dir = std::env::temp_dir().join(format!("xatu-cryo-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let cryo = dir.join("cryo");
            if let Some(script) = script {
                std::fs::write(&cryo, format!("#!/bin/sh\n{script}\n")).unwrap();
                std::fs::set_permissions(&cryo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            }
            let runner = Runner::new(
                CryoConfig {
                    binary_path: cryo.to_string_lossy().into_owned(),
                    output_dir: dir.join("out").to_string_lossy().into_owned(),
                    ..CryoConfig::default()
                },
                "http://127.0.0.1:1".into(),
            );
            Self { dir, runner }
        }

        async fn fail(&self) -> anyhow::Error {
            let err = self
                .runner
                .collect("blocks", 5, 6, &["block_number"])
                .await
                .err()
                .unwrap();
            assert!(err.to_string().contains("blocks [5:6]"), "{err:#}");
            assert_eq!(std::fs::read_dir(self.dir.join("out")).unwrap().count(), 0);
            err
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn missing_binary_is_an_io_error() {
        let fixture = Fixture::new(None);
        let err = fixture.fail().await;
        let io = err.downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn non_zero_exit_keeps_status_and_output() {
        let fixture = Fixture::new(Some("echo boom; echo detail >&2; exit 3"));
        let err = fixture.fail().await;
        let exit = err.downcast_ref::<ExitError>().unwrap();
        assert_eq!(exit.status.code(), Some(3));
        assert_eq!(exit.output, "boom; stderr: detail");
    }

    #[tokio::test]
    async fn killed_process_reports_the_signal() {
        let fixture = Fixture::new(Some("kill -9 $$"));
        let err = fixture.fail().await;
        let exit = err.downcast_ref::<ExitError>().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&exit.status),
            Some(9)
        );
    }

    #[tokio::test]
    async fn rejects_inverted_range() {
        let fixture = Fixture::new(None);
        let err = fixture.runner.collect("blocks", 6, 5, &[]).await.err().unwrap();
        assert_eq!(err.to_string(), "invalid range: to (5) < from (6)");
    }

    #[tokio::test]
    async fn cancelled_collection_removes_its_output() {
        let dir = std::env::temp_dir().join(format!("xatu-cryo-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cryo = dir.join("cryo");
        std::fs::write(&cryo, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&cryo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let out = dir.join("out");
        let runner = Runner::new(
            CryoConfig {
                binary_path: cryo.to_string_lossy().into_owned(),
                output_dir: out.to_string_lossy().into_owned(),
                ..CryoConfig::default()
            },
            "http://127.0.0.1:1".into(),
        );
        let task = tokio::spawn(async move { runner.collect("blocks", 5, 6, &[]).await.map(|_| ()) });
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while std::fs::read_dir(&out).map_or(0, Iterator::count) == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! `ClickHouse` writer, route catalog and output sink shared by consumoor and the
//! `clickhouse` output of every component (Go's `pkg/clickhouse` and `pkg/output/clickhouse`).

mod client;
pub mod config;
pub mod dsn;
pub mod limiter;
pub mod migration;
mod native;
pub mod route;
pub mod router;
pub mod sink;
pub mod telemetry;
mod tls;
mod writer;

pub use client::{Client, quote};
pub use native::{Row, Value};
pub use writer::{FlushResult, TableEvents, Writer};

use std::sync::LazyLock;

use regex::Regex;

const PERMANENT_CODES: &[i32] = &[70, 6, 72, 38, 41, 349, 117, 321, 43, 115, 36, 62];
const RETRYABLE_CODES: &[i32] = &[159, 203, 202, 209, 210];
const TRANSIENT_PATTERNS: &[&str] = &[
    "connection reset by peer",
    "connection refused",
    "broken pipe",
    "unexpected eof",
    "read: eof",
    "write: eof",
    "i/o timeout",
    "operation timed out",
    "temporary failure",
    "server is overloaded",
    "too many connections",
];

static CODE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"Code: (\d+)").ok());

#[derive(Debug, Clone, thiserror::Error)]
pub enum WriteError {
    #[error("{0}")]
    InputPrep(String),
    #[error("flatten failed: {0}")]
    Flatten(String),
    #[error("invalid canonical event: {0}")]
    InvalidCanonical(String),
    #[error("adaptive limiter rejected: limit exceeded")]
    LimiterRejected,
    #[error("{message}")]
    ClickHouse { code: Option<i32>, message: String },
    #[error("{0}")]
    Transport(String),
    #[error("timeout expired")]
    Timeout,
    #[error("context canceled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

impl WriteError {
    pub fn from_client(err: &clickhouse::error::Error) -> Self {
        use clickhouse::error::Error as E;
        match err {
            E::BadResponse(msg) => Self::ClickHouse {
                code: CODE_RE
                    .as_ref()
                    .and_then(|re| re.captures(msg))
                    .and_then(|c| c[1].parse().ok()),
                message: msg.clone(),
            },
            E::Network(e) => {
                let mut message = format!("network error: {e}");
                let mut source = e.source();
                while let Some(s) = source {
                    message = format!("{message}: {s}");
                    source = s.source();
                }
                Self::Transport(message)
            }
            E::TimedOut => Self::Timeout,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn is_permanent(&self) -> bool {
        match self {
            Self::InputPrep(_) | Self::Flatten(_) => true,
            Self::ClickHouse { code: Some(code), .. } => PERMANENT_CODES.contains(code),
            _ => false,
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Self::ClickHouse { code: Some(code), .. } => RETRYABLE_CODES.contains(code),
            Self::Transport(_) | Self::Timeout => true,
            Self::ClickHouse { code: None, message } | Self::Other(message) => {
                let lower = message.to_lowercase();
                TRANSIENT_PATTERNS.iter().any(|p| lower.contains(p))
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("table {table} write failed: {cause}")]
pub struct TableWriteError {
    pub table: String,
    pub cause: WriteError,
}

impl TableWriteError {
    pub fn is_permanent(&self) -> bool {
        self.cause.is_permanent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_clickhouse_exceptions() {
        let e = WriteError::from_client(&clickhouse::error::Error::BadResponse(
            "Code: 27. DB::Exception: Cannot parse input".into(),
        ));
        assert!(!e.is_permanent());
        let e = WriteError::from_client(&clickhouse::error::Error::BadResponse(
            "Code: 6. DB::Exception: Cannot parse text".into(),
        ));
        assert!(e.is_permanent());
        assert!(!e.is_retryable());
        let e = WriteError::from_client(&clickhouse::error::Error::BadResponse(
            "Code: 159. DB::Exception: Timeout exceeded".into(),
        ));
        assert!(e.is_retryable());
        assert!(WriteError::Flatten("x".into()).is_permanent());
        assert!(!WriteError::InvalidCanonical("x".into()).is_permanent());
    }
}

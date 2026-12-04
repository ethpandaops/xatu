//! Profiling endpoints with the `net/http/pprof` HTTP interface, served when a
//! component sets `pprofAddr`.
//!
//! `/debug/pprof/profile` returns a CPU profile and `/debug/pprof/heap` a
//! jemalloc heap profile, both gzipped pprof protobufs readable by
//! `go tool pprof`. The interface's Go runtime profiles (goroutine, mutex and
//! the like) return 404.
//!
//! The heap profile needs the `heap-profiling` feature, which builds jemalloc
//! with profiling support. That build roughly doubles jemalloc's alloc/free
//! cost even while sampling is inactive, so it is off by default.

use std::{collections::HashMap, fmt::Write as _, io::Write, time::Duration};
#[cfg(feature = "heap-profiling")]
use std::{io::Read, sync::Arc};

#[cfg(feature = "heap-profiling")]
use anyhow::Context;
use anyhow::{Result, anyhow};
use axum::{
    Router,
    extract::{Path, Query},
    http::{HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
#[cfg(feature = "heap-profiling")]
use flate2::read::GzDecoder;
use flate2::{Compression, write::GzEncoder};
#[cfg(feature = "heap-profiling")]
use jemalloc_pprof::JemallocProfCtl;
use pprof::protos::Message;
#[cfg(feature = "heap-profiling")]
use tokio::sync::Mutex;

const NOSNIFF: (HeaderName, &str) = (header::X_CONTENT_TYPE_OPTIONS, "nosniff");
const TEXT: &str = "text/plain; charset=utf-8";
const CPU_SAMPLE_HZ: i32 = 100;
const MAX_CPU_PROFILE_SECONDS: i64 = 3600;
const UNWIND_BLOCKLIST: [&str; 4] = ["libc", "libgcc", "pthread", "vdso"];
#[cfg(feature = "heap-profiling")]
const HEAP_DROP_FRAMES: &str = r"_rjem_\w+|do_rallocx|imalloc\w*|ialloc\w*|prof_backtrace\w*|(__rustc::)?__rust_(alloc|alloc_zeroed|realloc)|<tikv_jemallocator::Jemalloc as core::alloc::global::GlobalAlloc>::\w+";
const UNSUPPORTED_PROFILES: [&str; 8] = [
    "allocs",
    "block",
    "goroutine",
    "goroutineleak",
    "mutex",
    "symbol",
    "threadcreate",
    "trace",
];
const PROFILES: [(&str, &str); 3] = [
    ("cmdline", "The command line invocation of the current program"),
    (
        "heap",
        "A sampling of memory allocations of live objects, recorded by jemalloc since the pprof server started.",
    ),
    (
        "profile",
        "CPU profile. You can specify the duration in the seconds GET parameter. After you get the profile file, use the go tool pprof command to investigate the profile.",
    ),
];

/// Binds `addr` (`host:port`, or `:port` for every interface), activates jemalloc heap
/// sampling and serves the profiling endpoints in the background.
///
/// Fails with `listen tcp <addr>: bind: <reason>` when the address
/// cannot be bound.
pub async fn serve(addr: &str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(crate::metrics::normalize_addr(addr))
        .await
        .map_err(|e| anyhow!("listen tcp {addr}: bind: {}", os_error_text(&e)))?;
    #[cfg(feature = "heap-profiling")]
    activate_heap_profiling().await;
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router()).await {
            tracing::error!(error = %e, "pprof server failed");
        }
    });
    Ok(())
}

fn router() -> Router {
    Router::new()
        .route("/debug/pprof", get(redirect_index))
        .route("/debug/pprof/", get(index))
        .route("/debug/pprof/cmdline", get(cmdline))
        .route("/debug/pprof/profile", get(cpu_profile))
        .route("/debug/pprof/heap", get(heap_profile))
        .route("/debug/pprof/{*name}", get(unknown_profile))
        .fallback(not_found)
}

#[cfg(feature = "heap-profiling")]
fn heap_profiler() -> Option<&'static Arc<Mutex<JemallocProfCtl>>> {
    if tikv_jemalloc_ctl::profiling::prof::read().unwrap_or(false) {
        jemalloc_pprof::PROF_CTL.as_ref()
    } else {
        None
    }
}

#[cfg(feature = "heap-profiling")]
async fn activate_heap_profiling() {
    let Some(ctl) = heap_profiler() else {
        return;
    };
    let mut ctl = ctl.lock().await;
    if !ctl.activated()
        && let Err(e) = ctl.activate()
    {
        tracing::warn!(error = %e, "Failed to activate jemalloc heap profiling");
    }
}

fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

fn serve_error(status: StatusCode, text: &str) -> Response {
    (
        status,
        [
            NOSNIFF,
            (header::CONTENT_TYPE, TEXT),
            (HeaderName::from_static("x-go-pprof"), "1"),
        ],
        format!("{text}\n"),
    )
        .into_response()
}

fn attachment(name: &str, body: Vec<u8>) -> Response {
    (
        [
            NOSNIFF,
            (header::CONTENT_TYPE, "application/octet-stream"),
            (
                header::CONTENT_DISPOSITION,
                &format!("attachment; filename=\"{name}\""),
            ),
        ],
        body,
    )
        .into_response()
}

async fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [NOSNIFF, (header::CONTENT_TYPE, TEXT)],
        "404 page not found\n",
    )
        .into_response()
}

async fn redirect_index() -> Response {
    (
        StatusCode::TEMPORARY_REDIRECT,
        [
            (header::LOCATION, "/debug/pprof/"),
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        ],
        "<a href=\"/debug/pprof/\">Temporary Redirect</a>.\n\n",
    )
        .into_response()
}

async fn index() -> Response {
    let rows = PROFILES.iter().fold(String::new(), |mut out, (name, _)| {
        let _ = writeln!(out, "<tr><td>0</td><td><a href='{name}'>{name}</a></td></tr>");
        out
    });
    let descriptions = PROFILES.iter().fold(String::new(), |mut out, (name, desc)| {
        let _ = writeln!(out, "<li><div class=profile-name>{name}: </div> {desc}</li>");
        out
    });
    let html = format!(
        "<html>\n<head>\n<title>/debug/pprof/</title>\n<style>\n.profile-name{{\n\tdisplay:inline-block;\n\twidth:6rem;\n}}\n</style>\n</head>\n<body>\n/debug/pprof/\n<br>\n<br>\nTypes of profiles available:\n<table>\n<thead><td>Count</td><td>Profile</td></thead>\n{rows}</table>\n<br>\n<p>\nProfile Descriptions:\n<ul>\n{descriptions}</ul>\n</p>\n</body>\n</html>"
    );
    (
        [NOSNIFF, (header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response()
}

async fn cmdline() -> Response {
    let args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    ([NOSNIFF, (header::CONTENT_TYPE, TEXT)], args.join("\0")).into_response()
}

async fn unknown_profile(Path(name): Path<String>) -> Response {
    if UNSUPPORTED_PROFILES.contains(&name.as_str()) {
        serve_error(
            StatusCode::NOT_FOUND,
            &format!(
                "Unknown profile: {name} is a Go runtime profile with no equivalent in this implementation"
            ),
        )
    } else {
        serve_error(StatusCode::NOT_FOUND, "Unknown profile")
    }
}

async fn cpu_profile(Query(query): Query<HashMap<String, String>>) -> Response {
    let seconds = query
        .get("seconds")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(30);
    if seconds > MAX_CPU_PROFILE_SECONDS {
        return serve_error(
            StatusCode::BAD_REQUEST,
            &format!("profile duration of {seconds}s exceeds the limit of {MAX_CPU_PROFILE_SECONDS}s"),
        );
    }
    let guard = match pprof::ProfilerGuardBuilder::default()
        .frequency(CPU_SAMPLE_HZ)
        .blocklist(&UNWIND_BLOCKLIST)
        .build()
    {
        Ok(guard) => guard,
        Err(pprof::Error::Running) => {
            return serve_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not enable CPU profiling: cpu profiling already in use",
            );
        }
        Err(e) => {
            return serve_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Could not enable CPU profiling: {e}"),
            );
        }
    };
    tokio::time::sleep(Duration::from_secs(seconds.unsigned_abs())).await;
    let encoded = tokio::task::spawn_blocking(move || {
        let report = guard.report().build();
        drop(guard);
        let profile = report?.pprof()?;
        gzip(&profile.write_to_bytes()?)
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|r: Result<Vec<u8>>| r);
    match encoded {
        Ok(body) => attachment("profile", body),
        Err(e) => serve_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("failed to collect profile: {e}"),
        ),
    }
}

#[cfg(feature = "heap-profiling")]
async fn heap_profile() -> Response {
    let Some(ctl) = heap_profiler() else {
        return serve_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not collect heap profile: jemalloc heap profiling is not enabled in this binary",
        );
    };
    let mut ctl = ctl.clone().lock_owned().await;
    let dumped = tokio::task::spawn_blocking(move || drop_allocator_frames(&ctl.dump_pprof()?))
        .await
        .context("heap profile task failed")
        .and_then(|r| r);
    match dumped {
        Ok(body) => attachment("heap", body),
        Err(e) => serve_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("failed to collect profile: {e}"),
        ),
    }
}

#[cfg(not(feature = "heap-profiling"))]
async fn heap_profile() -> Response {
    serve_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not collect heap profile: jemalloc heap profiling is not enabled in this binary",
    )
}

// jemalloc records the allocator and its sampling internals as the innermost frames, so pprof's `drop_frames`
// is set to attribute each allocation to the code that requested it.
#[cfg(feature = "heap-profiling")]
fn drop_allocator_frames(gzipped: &[u8]) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    GzDecoder::new(gzipped).read_to_end(&mut raw)?;
    let mut profile = pprof::protos::Profile::parse_from_bytes(&raw)?;
    profile.drop_frames = profile.string_table.len() as i64;
    profile.string_table.push(HEAP_DROP_FRAMES.to_string());
    gzip(&profile.write_to_bytes()?)
}

fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

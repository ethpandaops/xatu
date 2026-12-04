use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::BufRead;

use base64::Engine;
use prost::Message;
use serde::Deserialize;
use serde_json::Value;
use xatu_proto::xatu::DecoratedEvent;

use crate::route::{Route, all};

#[derive(Deserialize)]
struct Record {
    id: u64,
    kind: String,
    #[serde(default)]
    cleared: String,
    event: String,
    #[serde(default)]
    results: Vec<Expected>,
}

#[derive(Deserialize)]
struct Expected {
    table: String,
    process: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    rows: Vec<serde_json::Map<String, Value>>,
}

#[derive(Default)]
struct TableStats {
    total: usize,
    ok: usize,
    diffs: Vec<String>,
}

fn same(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Null, Value::Array(a)) | (Value::Array(a), Value::Null) => a.is_empty(),
        (Value::Null, Value::Object(o)) | (Value::Object(o), Value::Null) => o.is_empty(),
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
                return x == y;
            }
            if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
                return x == y;
            }
            let (x, y) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
            (x - y).abs() <= 1e-6 * x.abs().max(y.abs())
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => want == got,
    }
}

pub(super) fn compare_rows(
    want: &[serde_json::Map<String, Value>],
    got: &[serde_json::Map<String, Value>],
) -> Option<String> {
    if want.len() != got.len() {
        return Some(format!("rows want={} got={}", want.len(), got.len()));
    }
    for (i, (g, r)) in want.iter().zip(got).enumerate() {
        let mut keys: Vec<&String> = g.keys().chain(r.keys()).collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            if k == "updated_date_time" {
                continue;
            }
            let gv = g.get(k).unwrap_or(&Value::Null);
            let rv = r.get(k).unwrap_or(&Value::Null);
            if !same(gv, rv) {
                return Some(format!("row {i} column {k}: want={gv} got={rv}"));
            }
        }
    }
    None
}

#[test]
#[ignore = "audit against a historical Go corpus: set CONSUMOOR_GOLDEN to its JSON lines file, and optionally CONSUMOOR_GOLDEN_TABLES to a table regex"]
fn golden() {
    let path = std::env::var("CONSUMOOR_GOLDEN").expect("CONSUMOOR_GOLDEN names the corpus");
    let filter = std::env::var("CONSUMOOR_GOLDEN_TABLES")
        .ok()
        .map(|f| regex::Regex::new(&f).expect("valid table regex"));
    let routes: BTreeMap<&'static str, Box<dyn Route>> =
        all().into_iter().map(|r| (r.table_name(), r)).collect();
    let file = std::fs::File::open(&path).expect("open golden file");
    let mut stats: BTreeMap<String, TableStats> = BTreeMap::new();
    for line in std::io::BufReader::new(file).lines() {
        let line = line.expect("read line");
        let rec: Record = serde_json::from_str(&line).expect("parse record");
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&rec.event)
            .expect("base64");
        let event = DecoratedEvent::decode(raw.as_slice()).expect("decode event");
        for res in &rec.results {
            if filter.as_ref().is_some_and(|f| !f.is_match(&res.table)) {
                continue;
            }
            let st = stats.entry(res.table.clone()).or_default();
            st.total += 1;
            let Some(route) = routes.get(res.table.as_str()) else {
                st.diffs.push("no route".into());
                continue;
            };
            let ctx = format!("#{} {} [{}]", rec.id, rec.kind, rec.cleared);
            let process = route.should_process(&event);
            if process != res.process {
                st.diffs.push(format!(
                    "{ctx}: should_process want={} got={process}",
                    res.process
                ));
                continue;
            }
            if !process {
                st.ok += 1;
                continue;
            }
            let mut batch = route.new_batch();
            let outcome = batch.flatten_to(&event);
            let diff = match (res.error.as_str(), outcome) {
                ("", Ok(())) => compare_rows(&res.rows, &batch.snapshot()),
                ("invalid" | "panic", Err(e)) if e.is_invalid() => None,
                ("other", Err(e)) if !e.is_invalid() => None,
                (want, Ok(())) => Some(format!("want error {want} ({}) but got ok", res.message)),
                (want, Err(e)) => Some(format!("want error `{want}` ({}) got error {e}", res.message)),
            };
            match diff {
                None => st.ok += 1,
                Some(d) => st.diffs.push(format!("{ctx}: {d}")),
            }
        }
    }
    let mut report = String::from("table\tok\ttotal\n");
    let mut bad = 0;
    for (table, st) in &stats {
        let _ = writeln!(report, "{table}\t{}\t{}", st.ok, st.total);
        if !st.diffs.is_empty() {
            bad += 1;
            eprintln!("MISMATCH {table}: {}/{} ok", st.ok, st.total);
            for d in st.diffs.iter().take(4) {
                eprintln!("    {d}");
            }
        }
    }
    let cases: usize = stats.values().map(|st| st.total).sum();
    eprintln!(
        "golden: {} tables, {cases} cases, {} with mismatches",
        stats.len(),
        bad
    );
    if let Ok(out) = std::env::var("CONSUMOOR_GOLDEN_REPORT") {
        std::fs::write(out, report).expect("write report");
    }
    assert!(cases > 0, "the corpus and table filter select no cases");
    assert_eq!(bad, 0, "golden mismatches");
}

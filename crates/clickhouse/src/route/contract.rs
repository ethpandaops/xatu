use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use xatu_proto::xatu::DecoratedEvent;

use crate::route::golden::compare_rows;
use crate::route::{FlattenError, all, snapshot::Row};

const FIXTURE: &str = include_str!("../../tests/fixtures/row_contract.yaml");

const REQUIRED_TABLES: [&str; 4] = [
    "beacon_api_eth_v1_events_head",
    "canonical_beacon_validators",
    "mempool_transaction",
    "libp2p_connected",
];

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    event: Value,
    #[serde(default)]
    tables: BTreeMap<String, Vec<Row>>,
    #[serde(default)]
    invalid: BTreeSet<String>,
    #[serde(default)]
    readback: BTreeMap<String, Value>,
}

fn fixture() -> Fixture {
    let mut yaml: serde_yaml::Value = serde_yaml::from_str(FIXTURE).unwrap();
    yaml.apply_merge().unwrap();
    serde_yaml::from_value(yaml).unwrap()
}

#[test]
fn routes_write_the_rows_the_contract_fixture_expects() {
    let routes = all();
    let mut mismatches = Vec::new();
    for case in fixture().cases {
        let event: DecoratedEvent =
            serde_json::from_value(case.event).unwrap_or_else(|e| panic!("{}: event: {e}", case.name));
        let name = crate::router::event_name(&event);
        let accepting: BTreeSet<&str> = routes
            .iter()
            .filter(|r| r.event_names().contains(&name) && r.should_process(&event))
            .map(|r| r.table_name())
            .collect();
        let declared: BTreeSet<&str> = case
            .tables
            .keys()
            .chain(&case.invalid)
            .chain(case.readback.keys())
            .map(String::as_str)
            .collect();
        assert_eq!(
            accepting, declared,
            "{}: tables the event is routed to",
            case.name
        );
        for route in routes.iter().filter(|r| declared.contains(r.table_name())) {
            let table = route.table_name();
            let mut batch = route.new_batch();
            let outcome = batch.flatten_to(&event);
            if case.invalid.contains(table) {
                assert!(
                    outcome.as_ref().is_err_and(FlattenError::is_invalid),
                    "{}: {table}: want an invalid event, got {outcome:?}",
                    case.name
                );
                continue;
            }
            if let Err(e) = outcome {
                mismatches.push(format!("{}: {table}: {e}", case.name));
                continue;
            }
            let Some(want) = case.tables.get(table) else {
                continue;
            };
            let columns: BTreeSet<&str> = route
                .columns()
                .iter()
                .copied()
                .filter(|c| *c != "updated_date_time")
                .collect();
            for (i, row) in want.iter().enumerate() {
                let listed: BTreeSet<&str> = row.keys().map(String::as_str).collect();
                assert_eq!(
                    listed, columns,
                    "{}: {table} row {i} lists every column but updated_date_time",
                    case.name
                );
            }
            if let Some(diff) = compare_rows(want, &batch.snapshot()) {
                mismatches.push(format!("{}: {table}: {diff}", case.name));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn the_contract_fixture_covers_the_required_routes_and_shapes() {
    let cases = fixture().cases;
    let tables: Vec<(&str, &Vec<Row>)> = cases
        .iter()
        .flat_map(|c| c.tables.iter().map(|(t, rows)| (t.as_str(), rows)))
        .collect();
    for required in REQUIRED_TABLES {
        assert!(
            tables.iter().any(|(t, rows)| *t == required && !rows.is_empty()),
            "the fixture expects rows in {required}"
        );
    }
    assert!(
        tables.iter().any(|(_, rows)| rows.len() > 1),
        "the fixture has an event that writes several rows"
    );
    assert!(
        tables
            .iter()
            .flat_map(|(_, rows)| rows.iter())
            .any(|row| row.values().any(Value::is_null)),
        "the fixture expects a null value"
    );
    assert!(
        cases.iter().any(|c| !c.invalid.is_empty()),
        "the fixture has an event that is rejected as invalid"
    );
}

#[test]
fn an_item_that_fails_to_convert_leaves_no_rows_of_its_event() {
    let event: DecoratedEvent = serde_json::from_value(serde_json::json!({
        "event": {"name": "EXECUTION_CANONICAL_BALANCE_DIFFS"},
        "EXECUTION_CANONICAL_BALANCE_DIFFS": {"balance_diffs": [
            {"from_value": "1", "to_value": "2"},
            {"from_value": "not a number", "to_value": "2"},
        ]},
    }))
    .unwrap();
    let route = all()
        .into_iter()
        .find(|r| r.table_name() == "canonical_execution_balance_diffs")
        .unwrap();
    let mut batch = route.new_batch();

    let outcome = batch.flatten_to(&event);

    assert!(
        outcome.as_ref().is_err_and(FlattenError::is_invalid),
        "{outcome:?}"
    );
    assert_eq!(
        batch.rows(),
        0,
        "the valid first item is not written without the second"
    );
}

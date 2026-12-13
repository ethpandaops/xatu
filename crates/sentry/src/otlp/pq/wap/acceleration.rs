use xatu_proto::{
    pbjson_types::UInt64Value,
    xatu::telemetry::pq::{Time, WapAcceleration, WapAccelerationHook, WapRequests},
};

use super::{COVERAGE, MAX_COUNT, OBSERVED, UNREACHED, elapsed_us, optional_vector, piece_vector};
use crate::otlp::{
    decode::{Object, WAP_PIECE_BITMAP},
    pq::{
        types::{
            MISSING_KEY, NOT_EXPOSED, point_missing, point_time, ref_fields, time_of, uint_or_missing, val,
        },
        wire06::{PIECE_COUNT, Receive, mono},
    },
};

const STRATEGIES: &[&str] = &["baseline", "parallel", "redundant", "hedged"];

pub(super) fn hook(o: &Object<'_>) -> Option<WapAccelerationHook> {
    let h = o.object("acceleration", false)?;
    let coverage = h.enumeration("coverage", true, COVERAGE);
    let mut strategies = Vec::new();
    if coverage == OBSERVED {
        let (values, _) = h.list("strategies", true);
        if values.is_empty() || values.len() > STRATEGIES.len() {
            h.fail(
                "strategies",
                format_args!("expected a nonempty subset of {STRATEGIES:?}"),
            );
        }
        for v in values.iter().take(STRATEGIES.len()) {
            let name = h.decoder().string_value(&h.path("strategies"), Some(v));
            if !STRATEGIES.contains(&name.as_str()) || strategies.contains(&name) {
                h.fail("strategies", format_args!("unknown or duplicate strategy"));
            }
            strategies.push(name);
        }
    }
    let description = h.string("description", true);
    h.done();
    Some(WapAccelerationHook {
        coverage,
        description,
        strategies,
    })
}

fn count(o: &Object<'_>, key: &str, min: u64, max: u64) -> Option<UInt64Value> {
    let n = o.uint(key, true, min)?;
    if n.value > max {
        o.fail(key, format_args!("count exceeds {max}"));
    }
    Some(n)
}

fn snapshot(
    o: &Object<'_>,
    key: &str,
    coverage_key: &str,
    limit: u64,
) -> (Option<UInt64Value>, Option<UInt64Value>, String) {
    let remaining = count(o, key, 1, limit);
    let (coverage, missing) = uint_or_missing(o, coverage_key, &[NOT_EXPOSED]);
    if val(coverage.as_ref()) > val(remaining.as_ref()) {
        o.fail(
            coverage_key,
            format_args!("provider coverage exceeds missing pieces"),
        );
    }
    (remaining, coverage, missing)
}

pub(in crate::otlp::pq) fn capture(
    o: &Object<'_>,
    receive: &Receive<'_>,
    requests: Option<&WapRequests>,
) -> Option<WapAcceleration> {
    let a = o.object("wap_acceleration", false)?;
    let Some(requests) = requests.filter(|r| matches!(r.sample.as_str(), "duty" | "both")) else {
        o.fail(
            "wap_acceleration",
            format_args!("requires duty or both request sampling"),
        );
        return None;
    };
    let duty_record = a.object("duty", true)?;
    let (duty, duty_missing, duty_revision) = if duty_record.has(MISSING_KEY) {
        let missing = duty_record.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
        duty_record.done();
        (None, missing, None)
    } else {
        (
            Some(ref_fields(&duty_record)),
            String::new(),
            a.uint("duty_revision", true, 0),
        )
    };
    let strategy = a.enumeration("strategy", true, STRATEGIES);
    let activated_at = time_of(&a, "activated_at", false);
    let (
        pieces_remaining,
        max_provider_coverage_at_eligibility,
        max_provider_coverage_at_eligibility_missing,
    ) = snapshot(
        &a,
        "pieces_remaining",
        "max_provider_coverage_at_eligibility",
        PIECE_COUNT as u64,
    );
    let (
        pieces_remaining_at_activation,
        max_provider_coverage_at_activation,
        max_provider_coverage_at_activation_missing,
    ) = if activated_at.is_some() {
        if strategy == "baseline" {
            a.fail("activated_at", format_args!("baseline cannot activate"));
        }
        snapshot(
            &a,
            "pieces_remaining_at_activation",
            "max_provider_coverage_at_activation",
            val(pieces_remaining.as_ref()),
        )
    } else {
        (None, None, String::new())
    };
    let (first_request_batch_size, first_request_batch_size_missing) =
        optional_vector(&a, "first_request_batch_size", true, PIECE_COUNT as u32);
    let (advertising_providers, advertising_providers_missing) =
        optional_vector(&a, "advertising_providers", true, MAX_COUNT);
    let (peak, _) = a.list("max_concurrent_requests", true);
    let result = WapAcceleration {
        strategy,
        duty,
        duty_missing,
        duty_revision,
        committee_index: a.uint("committee_index", true, 0),
        eligible_at: time_of(&a, "eligible_at", true),
        activated_at,
        ended_at: time_of(&a, "ended_at", true),
        termination: a.enumeration(
            "termination",
            true,
            &[
                "complete",
                "deadline",
                "superseded",
                "cancelled",
                "ineligible",
                "tracker_closed",
            ],
        ),
        max_outstanding_per_peer: count(&a, "max_outstanding_per_peer", 1, u64::from(MAX_COUNT)),
        pieces_remaining,
        max_provider_coverage_at_eligibility,
        max_provider_coverage_at_eligibility_missing,
        pieces_remaining_at_activation,
        max_provider_coverage_at_activation,
        max_provider_coverage_at_activation_missing,
        accelerated_requests: a.matching("accelerated_requests", true, &WAP_PIECE_BITMAP),
        redundant_requests: a.matching("redundant_requests", true, &WAP_PIECE_BITMAP),
        distinct_providers_used: count(&a, "distinct_providers_used", 0, u64::from(MAX_COUNT)),
        first_request_batch_size,
        first_request_batch_size_missing,
        advertising_providers,
        advertising_providers_missing,
        max_concurrent_requests: piece_vector(&a, "max_concurrent_requests", peak, MAX_COUNT),
    };
    a.done();
    if result.termination == "tracker_closed"
        && (!o.has("terminal") || result.ended_at.as_ref() != receive.occurrence)
    {
        a.fail(
            "ended_at",
            format_args!("tracker_closed requires incomplete tracker closure"),
        );
    }
    check_episode(&a, &result, receive, requests);
    Some(result)
}

fn check_snapshot(
    o: &Object<'_>,
    key: &str,
    point: &Time,
    remaining: Option<&UInt64Value>,
    retained: &[Option<u128>],
) {
    let now = u128::from(mono(point));
    let missing = retained.iter().filter(|x| x.is_none_or(|ns| ns > now)).count();
    let possible = retained
        .iter()
        .filter(|x| x.is_none_or(|ns| ns + 999 >= now))
        .count();
    if !(missing as u64..=possible as u64).contains(&val(remaining)) {
        o.fail(
            key,
            format_args!("missing pieces disagree with observed retention"),
        );
    }
}

fn check_episode(o: &Object<'_>, a: &WapAcceleration, receive: &Receive<'_>, requests: &WapRequests) {
    let (Some(start), Some(eligible), Some(end), Some(progress)) =
        (&requests.started, &a.eligible_at, &a.ended_at, receive.progress)
    else {
        return;
    };
    let active = a.activated_at.as_ref().unwrap_or(eligible);
    let ready = point_time(receive.ready);
    if point_missing(progress.header_ready.as_ref()) == "not_reached"
        || point_time(progress.header_ready.as_ref()).is_some_and(|h| elapsed_us(h, eligible).is_none())
        || elapsed_us(start, eligible).is_none()
        || elapsed_us(eligible, active).is_none()
        || elapsed_us(active, end).is_none()
        || [ready, receive.occurrence]
            .into_iter()
            .flatten()
            .any(|p| p.process_id == start.process_id && mono(p) < mono(end))
    {
        o.fail(
            "eligible_at",
            format_args!("invalid header, eligibility, activation or end on tracker clock"),
        );
        return;
    }
    let first = point_time(progress.first_valid_piece.as_ref()).map(mono);
    let retained: Vec<_> = progress
        .piece_offsets_us
        .iter()
        .map(|&us| {
            first
                .filter(|_| us != UNREACHED)
                .map(|ns| u128::from(ns) + u128::from(us) * 1000)
        })
        .collect();
    check_snapshot(
        o,
        "pieces_remaining",
        eligible,
        a.pieces_remaining.as_ref(),
        &retained,
    );
    if a.activated_at.is_some() {
        check_snapshot(
            o,
            "pieces_remaining_at_activation",
            active,
            a.pieces_remaining_at_activation.as_ref(),
            &retained,
        );
    }
    let final_piece = retained
        .iter()
        .copied()
        .max()
        .flatten()
        .filter(|_| retained.iter().all(Option::is_some));
    let ended = u128::from(mono(end));
    if final_piece.is_some_and(|ns| ended >= ns + 1000)
        || (a.termination == "complete"
            && (final_piece.is_none_or(|ns| ended < ns) || ready.is_some_and(|p| p != end)))
    {
        o.fail(
            "ended_at",
            format_args!("episode end disagrees with final piece retention"),
        );
    }
    check_admissions(o, a, requests, &retained, start, active, end);
}

fn bitmap(s: &str) -> u64 {
    s.strip_prefix("0x")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .map_or(0, u64::swap_bytes)
}

fn check_admissions(
    o: &Object<'_>,
    a: &WapAcceleration,
    r: &WapRequests,
    retained: &[Option<u128>],
    start: &Time,
    active: &Time,
    end: &Time,
) {
    let accelerated = bitmap(&a.accelerated_requests);
    let redundant = bitmap(&a.redundant_requests);
    let providers = val(a.distinct_providers_used.as_ref());
    if u64::from(accelerated.count_ones()) > val(a.pieces_remaining_at_activation.as_ref())
        || redundant & !accelerated != 0
        || (a.strategy == "parallel" && redundant != 0)
        || (providers == 0) != (accelerated == 0)
    {
        o.fail(
            "accelerated_requests",
            format_args!("bitmaps conflict with activation, strategy or provider count"),
        );
    }
    let distinct = r.first_request_us.iter().filter(|&&t| t != UNREACHED).count();
    let mut attempts = 0;
    for (i, (&admission, &peak)) in r
        .first_request_us
        .iter()
        .zip(&a.max_concurrent_requests)
        .enumerate()
    {
        let bit = 1_u64 << i;
        let absent = admission == UNREACHED;
        let retries = r.retries.get(i).copied();
        if (peak == 0) != absent
            || retries.is_some_and(|n| peak > n + 1)
            || (redundant & bit != 0 && peak < 2)
        {
            o.fail(
                "max_concurrent_requests",
                format_args!("inconsistent concurrency at piece {i}"),
            );
        }
        if a.first_request_batch_size
            .get(i)
            .is_some_and(|&n| (n == 0) != absent || n as usize > distinct)
        {
            o.fail(
                "first_request_batch_size",
                format_args!("inconsistent first batch at piece {i}"),
            );
        }
        if let Some(&n) = a.advertising_providers.get(i)
            && ((absent && n != 0) || r.providers_at_request.get(i).is_some_and(|&p| p > n))
        {
            o.fail(
                "advertising_providers",
                format_args!("inconsistent advertisers at piece {i}"),
            );
        }
        if accelerated & bit != 0 {
            let first = u128::from(mono(start)) + u128::from(admission) * 1000;
            let earliest = first.max(u128::from(mono(active)));
            if absent
                || first > u128::from(mono(end))
                || (retries == Some(0) && first + 999 < u128::from(mono(active)))
                || retained
                    .get(i)
                    .is_some_and(|v| v.is_some_and(|ns| ns + 999 < earliest))
            {
                o.fail(
                    "accelerated_requests",
                    format_args!("no possible accelerated admission at piece {i}"),
                );
            }
            attempts += u64::from(retries.unwrap_or_default()) + 1;
        }
    }
    if !r.retries.is_empty() && providers > attempts {
        o.fail(
            "distinct_providers_used",
            format_args!("more providers than admitted attempts"),
        );
    }
}

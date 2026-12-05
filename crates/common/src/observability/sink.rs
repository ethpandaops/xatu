use std::{collections::HashMap, future::Future, sync::Arc};

use anyhow::{Result, anyhow};
use opentelemetry::{
    Context, KeyValue,
    baggage::BaggageExt,
    context::FutureExt,
    trace::{Status, TraceContextExt, Tracer},
};

use super::pipeline::{TRACER, enabled};

pub(crate) struct ExportSpan(Option<Context>);

impl ExportSpan {
    pub(crate) fn start(name: &'static str, num_events: usize) -> Self {
        if !enabled() {
            return Self(None);
        }
        let span = TRACER
            .span_builder(name)
            .with_attributes([KeyValue::new("num_events", num_events as i64)])
            .start_with_context(&*TRACER, &Context::new());
        Self(Some(Context::new().with_span(span)))
    }

    pub(crate) async fn active<F: Future>(&self, fut: F) -> F::Output {
        match &self.0 {
            Some(cx) => fut.with_context(cx.clone()).await,
            None => fut.await,
        }
    }

    pub(crate) fn record<T>(&self, result: &Result<T>) {
        if let (Some(cx), Err(e)) = (&self.0, result) {
            cx.span().set_status(Status::error(e.to_string()));
        }
    }
}

pub(crate) fn group_by_propagation<T>(items: &[Arc<T>], contexts: &[Context]) -> Vec<(Context, Vec<Arc<T>>)> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(Context, Vec<Arc<T>>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let cx = contexts.get(i).cloned().unwrap_or_default();
        let key = group_key(&cx);
        let at = *index.entry(key).or_insert_with(|| {
            groups.push((cx, Vec::new()));
            groups.len() - 1
        });
        groups[at].1.push(item.clone());
    }
    groups
}

fn group_key(cx: &Context) -> String {
    let span = cx.span();
    let sc = span.span_context();
    let mut baggage: Vec<String> = cx
        .baggage()
        .iter()
        .map(|(k, (v, m))| format!("{k}={v};{}", m.as_str()))
        .collect();
    baggage.sort_unstable();
    format!(
        "{}\0{}\0{:02x}\0{}\0{}\0{}",
        sc.trace_id(),
        sc.span_id(),
        sc.trace_flags().to_u8(),
        sc.is_remote(),
        sc.trace_state().header(),
        baggage.join("\0")
    )
}

pub(crate) fn join_errors(errors: &[anyhow::Error]) -> Result<()> {
    if errors.is_empty() {
        return Ok(());
    }
    Err(anyhow!(
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use opentelemetry::trace::{TraceId, TraceState};

    use super::*;
    use crate::observability::injected;

    #[test]
    fn groups_items_by_trace_context_in_first_seen_order() {
        let sc = |n: u8| {
            opentelemetry::trace::SpanContext::new(
                TraceId::from_bytes([n; 16]),
                opentelemetry::trace::SpanId::from_bytes([n; 8]),
                opentelemetry::trace::TraceFlags::SAMPLED,
                false,
                TraceState::default(),
            )
        };
        let a = Context::new().with_remote_span_context(sc(1));
        let b = Context::new().with_remote_span_context(sc(2));
        let items: Vec<Arc<u32>> = (0..4).map(Arc::new).collect();
        let groups = group_by_propagation(&items, &[a.clone(), b, a, Context::new()]);
        let ids: Vec<Vec<u32>> = groups
            .iter()
            .map(|(_, g)| g.iter().map(|i| **i).collect())
            .collect();
        assert_eq!(ids, vec![vec![0, 2], vec![1], vec![3]]);
        let headers = injected(&groups[0].0);
        assert_eq!(
            headers,
            vec![(
                "traceparent".to_string(),
                "00-01010101010101010101010101010101-0101010101010101-01".to_string()
            )]
        );
        assert_eq!(injected(&groups[2].0), Vec::<(String, String)>::new());
    }
}

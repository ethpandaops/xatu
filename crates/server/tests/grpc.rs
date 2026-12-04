use std::time::Duration;

#[tokio::test]
async fn unary_call_the_client_abandons_is_counted_as_internal() {
    let call = xatu_server::grpc::observe::<(), _>("fault.Service", "Abandoned", std::future::pending());
    assert!(
        tokio::time::timeout(Duration::from_millis(10), call)
            .await
            .is_err()
    );
    let text = xatu_common::metrics::gather_text();
    let handled: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("grpc_server_handled_total") && l.contains("grpc_method=\"Abandoned\""))
        .collect();
    assert_eq!(
        handled,
        [
            "grpc_server_handled_total{grpc_code=\"Internal\",grpc_method=\"Abandoned\",grpc_service=\"fault.Service\",grpc_type=\"unary\"} 1"
        ]
    );
}

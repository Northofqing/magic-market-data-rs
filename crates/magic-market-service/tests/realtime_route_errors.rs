//! Regression tests for realtime quote route error attribution.
//!
//! These drive the public `OperationRegistry` with real handlers, so the
//! routing and attempt-state contract is exercised end to end without IO.

use std::thread;
use std::time::Duration;

use magic_market_service::{
    CanonicalPayload, Capability, Operation, OperationRegistry, ProviderFailureKind, QueryCommand,
    QueryResult, ServiceError,
};

fn payload() -> CanonicalPayload {
    CanonicalPayload::new("test.request", 1, br#"{"value":1}"#.to_vec(), 1024).unwrap()
}

fn quote_capability(provider: &str) -> Capability {
    Capability {
        operation: Operation::RealtimeQuotes,
        repository_admitted: true,
        runtime_available: true,
        provider: provider.to_owned(),
        exact_scope: "A-share quote".to_owned(),
        blocker: None,
        diagnostic_available: false,
    }
}

fn command() -> QueryCommand {
    QueryCommand::new("route-errors", Operation::RealtimeQuotes, None, payload()).unwrap()
}

fn quote_result(provider: &str) -> QueryResult {
    QueryResult {
        provider: provider.to_owned(),
        batch_id: format!("batch-{provider}"),
        complete: true,
        observed_at: "2026-11-14T00:00:00Z".to_owned(),
        source_at: Some("2026-11-14".to_owned()),
        records: vec![
            CanonicalPayload::new("test.record", 1, br#"{"value":1}"#.to_vec(), 1024).unwrap(),
        ],
        repository_admitted: true,
        diagnostic_blocker: None,
    }
}

fn no_price(provider: &str, instruments: &[&str]) -> ServiceError {
    ServiceError::ProviderFailure {
        operation: Operation::RealtimeQuotes,
        provider: provider.to_owned(),
        kind: ProviderFailureKind::NoLastTradedPrice,
        provider_reason: "no last-traded price".to_owned(),
        instruments: instruments.iter().map(|code| (*code).to_owned()).collect(),
    }
}

#[test]
fn fast_no_price_does_not_preempt_slow_success() {
    let mut registry = OperationRegistry::all_unadmitted("missing");
    registry
        .register_handler(quote_capability("Sina"), |_| {
            Err(no_price("Sina", &["600519"]))
        })
        .unwrap();
    registry
        .register_handler(quote_capability("Tdx"), |_| {
            thread::sleep(Duration::from_millis(200));
            Ok(quote_result("Tdx"))
        })
        .unwrap();

    let result = registry
        .execute(command())
        .expect("the slow arm must still be able to win");
    assert_eq!(result.provider, "Tdx");
}

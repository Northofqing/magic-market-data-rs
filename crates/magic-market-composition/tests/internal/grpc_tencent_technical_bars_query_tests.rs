use super::register_tencent_technical_bars_client;
use magic_market_service::{CanonicalPayload, Operation, OperationRegistry, QueryCommand};
use magic_tencent_rs::{SnapshotTransport, TencentClient, TencentError};
use std::sync::{Arc, Mutex};

const MAXIMUM_PAYLOAD_BYTES: usize = 16 * 1024;
const EXPECTED_URL: &str =
    "https://web.ifzq.gtimg.cn/appstock/app/fqkline/get?param=sh600396,day,,,2,none";

// Synthetic native shape. Both rows are literals; the parser never computes them.
const NORMAL_JSON: &str = r#"{"code":0,"msg":"","data":{"sh600396":{"day":[["2026-07-22","12.98","14.92","14.92","12.90","2472884"],["2026-07-23","15.30","15.89","16.35","14.85","2873766"]]}}}"#;
// Only the later row's high changes (16.35 -> 16.00), which contradicts its close.
const INVALID_TAIL_JSON: &str = r#"{"code":0,"msg":"","data":{"sh600396":{"day":[["2026-07-22","12.98","14.92","14.92","12.90","2472884"],["2026-07-23","15.30","15.89","15.50","14.85","2873766"]]}}}"#;
const SOURCE_ERROR_JSON: &str = r#"{"code":1,"msg":"no data","data":{}}"#;
const UNORDERED_JSON: &str = r#"{"code":0,"msg":"","data":{"sh600396":{"day":[["2026-07-23","15.30","15.89","16.35","14.85","2873766"],["2026-07-22","12.98","14.92","14.92","12.90","2472884"]]}}}"#;

#[derive(Clone)]
struct BarsFixture {
    body: Vec<u8>,
    urls: Arc<Mutex<Vec<String>>>,
}

impl BarsFixture {
    fn new(body: &str) -> Self {
        Self {
            body: body.as_bytes().to_vec(),
            urls: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl SnapshotTransport for BarsFixture {
    fn get(&self, url: &str) -> Result<Vec<u8>, TencentError> {
        if url != EXPECTED_URL {
            return Err(TencentError::Protocol(format!(
                "technical-bars fixture expected a different URL: {url}"
            )));
        }
        self.urls.lock().unwrap().push(url.to_owned());
        Ok(self.body.clone())
    }
}

fn registry(fixture: BarsFixture) -> OperationRegistry {
    let client = TencentClient::with_transport(fixture);
    let mut registry = OperationRegistry::all_unadmitted("offline Tencent technical-bars contract");
    register_tencent_technical_bars_client(&mut registry, client, MAXIMUM_PAYLOAD_BYTES).unwrap();
    registry
}

fn command(request_id: &str) -> QueryCommand {
    QueryCommand::new(
        request_id,
        Operation::TechnicalBars,
        Some("Tencent".to_owned()),
        CanonicalPayload::new(
            "magic.market.technical_bars.request",
            1,
            br#"{"instrument":{"exchange":"Shanghai","code":"600396","asset_class":"Equity"},"interval":"Day","start":null,"end":null,"limit":2}"#.to_vec(),
            MAXIMUM_PAYLOAD_BYTES,
        )
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn registered_tencent_technical_bars_publishes_admitted_daily_rows_without_moving_averages() {
    let normal_fixture = BarsFixture::new(NORMAL_JSON);
    let normal_registry = registry(normal_fixture.clone());
    let result = normal_registry
        .execute(command("tencent-technical-bars-complete-control"))
        .unwrap();
    assert_eq!(result.provider, "Tencent");
    assert!(result.complete);
    assert!(result.repository_admitted);
    assert_eq!(result.diagnostic_blocker, None);
    assert_eq!(result.source_at.as_deref(), Some("2026-07-23"));
    assert_eq!(result.records.len(), 2);
    assert_eq!(normal_fixture.urls.lock().unwrap().len(), 1);
    assert!(result.batch_id.starts_with("tencent-web:"));
    assert!(result.batch_id.ends_with(":bars"));

    let rows = result
        .records
        .iter()
        .map(|payload| serde_json::from_slice::<serde_json::Value>(payload.data()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows[0]["bar"]["bar_start"], "2026-07-22");
    assert_eq!(rows[0]["bar"]["bar_end"], "2026-07-22");
    assert_eq!(rows[0]["bar"]["open"].as_f64(), Some(12.98));
    assert_eq!(rows[0]["bar"]["close"].as_f64(), Some(14.92));
    assert_eq!(rows[0]["bar"]["high"].as_f64(), Some(14.92));
    assert_eq!(rows[0]["bar"]["low"].as_f64(), Some(12.90));
    assert_eq!(rows[0]["bar"]["volume"].as_f64(), Some(2_472_884.0));
    assert_eq!(rows[0]["bar"]["adjustment"], "Unadjusted");
    assert_eq!(rows[0]["bar"]["provider"], "Tencent");
    assert!(rows[0]["ma5"].is_null());
    assert!(rows[0]["ma10"].is_null());
    assert!(rows[0]["ma20"].is_null());
    assert_eq!(rows[1]["bar"]["bar_start"], "2026-07-23");
    assert_eq!(rows[1]["bar"]["close"].as_f64(), Some(15.89));
    assert_eq!(rows[1]["evidence"]["source_at"], "2026-07-23");

    for (label, body) in [
        ("inconsistent OHLC", INVALID_TAIL_JSON),
        ("source code error", SOURCE_ERROR_JSON),
        ("unordered dates", UNORDERED_JSON),
    ] {
        let failing = registry(BarsFixture::new(body));
        let error = failing
            .execute(command(&format!("tencent-technical-bars-{label}")))
            .unwrap_err();
        let message = format!("{error}");
        assert!(
            message.contains("bar") || message.contains("Tencent"),
            "{label}: unexpected error {message}"
        );
    }
}

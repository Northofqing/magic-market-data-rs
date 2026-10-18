use std::time::{Duration, Instant};

use magic_eastmoney_rs::EastmoneyClient;
use magic_market_core::{AssetClass, BoardMembershipProvider, Exchange, InstrumentId};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runs: usize = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    let client = EastmoneyClient::with_timeout(Duration::from_secs(15))?;
    let instruments = vec![
        InstrumentId::new(Exchange::Shanghai, "600519", AssetClass::Equity)?,
        InstrumentId::new(Exchange::Shenzhen, "000338", AssetClass::Equity)?,
        InstrumentId::new(Exchange::Shanghai, "600396", AssetClass::Equity)?,
    ];
    for run in 1..=runs {
        let started = Instant::now();
        let batch = client.board_memberships(&instruments)?;
        println!(
            "run={run} elapsed_ms={} records={} complete={} issues={:?}",
            started.elapsed().as_millis(),
            batch.records().len(),
            batch.quality().is_complete(),
            batch.quality().issues()
        );
        for record in batch.records().iter().take(6) {
            println!(
                "  code={} category={:?} board_code={} board_name={}",
                record.instrument.code(),
                record.category,
                record.board_code,
                record.board_name
            );
        }
    }
    Ok(())
}

//! Live probe for the Eastmoney `BK####` board-constituent arm.
//!
//!     cargo run -q --example board_constituents_probe -p magic-eastmoney-rs -- BK1512 100
//!
//! Read-only: one board-quote read plus `ceil(min(total, limit)/100)` clist pages.

use std::time::{Duration, Instant};

use magic_eastmoney_rs::EastmoneyClient;
use magic_market_core::{
    BoardConstituentProvider, BoardConstituentRequest, NonEmptyText, PositiveU32,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let board = args.get(1).cloned().unwrap_or_else(|| "BK1512".to_owned());
    let limit: u32 = args
        .get(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let client = EastmoneyClient::with_timeout(Duration::from_secs(20))?;
    let request =
        BoardConstituentRequest::new(NonEmptyText::new(board)?, PositiveU32::new(limit)?)?;
    let started = Instant::now();
    let batch = client.board_constituents(&request)?;
    println!(
        "elapsed_ms={} records={} complete={} issues={:?}",
        started.elapsed().as_millis(),
        batch.records().len(),
        batch.quality().is_complete(),
        batch.quality().issues()
    );
    for record in batch.records().iter().take(10) {
        println!(
            "  code={} exchange={:?} board_code={} board_name={} category={:?} batch_id={}",
            record.instrument.code(),
            record.instrument.exchange(),
            record.board_code,
            record.board_name,
            record.category,
            record.evidence.batch_id()
        );
    }
    if let Some(last) = batch.records().last() {
        println!("last code={}", last.instrument.code());
    }
    Ok(())
}

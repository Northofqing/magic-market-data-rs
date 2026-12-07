use magic_eastmoney_rs::{EastmoneyClient, INSTITUTIONAL_HOLDINGS_ADMITTED};
use magic_market_core::{
    InstitutionalHolderType, InstitutionalHoldings, InstitutionalHoldingsRequest, IsoDate,
};
use std::error::Error;
use std::io::Write;

fn main() -> Result<(), Box<dyn Error>> {
    if !INSTITUTIONAL_HOLDINGS_ADMITTED {
        return Err("institutional holdings admission is false".into());
    }
    let report_date = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "2026-09-30".to_owned());
    let request = InstitutionalHoldingsRequest::new(
        IsoDate::new(report_date)?,
        vec![
            InstitutionalHolderType::Social,
            InstitutionalHolderType::BasicPension,
            InstitutionalHolderType::PensionProduct,
        ],
    )?;
    let client = EastmoneyClient::new()?;
    let batch = client.institutional_holdings(&request)?;
    println!(
        "records={} complete={} batch_id={:?} observed_at={} source_at={:?}",
        batch.records().len(),
        batch.quality().is_complete(),
        batch.provenance().batch_id(),
        batch.provenance().fetched_at(),
        batch.provenance().source_at(),
    );
    let mut counts = std::collections::BTreeMap::new();
    for record in batch.records() {
        *counts.entry(record.holder_type()).or_insert(0_usize) += 1;
    }
    for (holder_type, count) in counts {
        println!("{holder_type:?}={count}");
    }
    for record in batch.records().iter().take(3) {
        println!("{}", serde_json::to_string(record)?);
    }
    if let Ok(path) = std::env::var("MAGIC_INSTITUTIONAL_OUT") {
        let mut file = std::fs::File::create(path)?;
        for record in batch.records() {
            writeln!(file, "{}", serde_json::to_string(record)?)?;
        }
    }
    Ok(())
}

use crate::mapping::{optional_f64, optional_string, required_string};
use crate::{query_url, EastmoneyClient, EastmoneyError};
use magic_market_core::{
    unix_seconds_to_fixed_offset_rfc3339, AssetClass, DataBatch, Exchange, InstitutionalHolderType,
    InstitutionalHolding, InstitutionalHoldings, InstitutionalHoldingsRequest, InstrumentId,
    IsoDate, NonEmptyText, PositiveU32, Provenance, ProviderId, Quantity, Ratio, SourceEvidence,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Fixed public Eastmoney F10 ten-circulating-shareholder report is admitted
/// for one quarter end, A-share equities only, exact share counts, disclosure
/// date and page-level response hash.
pub const INSTITUTIONAL_HOLDINGS_ADMITTED: bool = true;

const ENDPOINT: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
const REPORT_NAME: &str = "RPT_F10_EH_FREEHOLDERS";
const PAGE_SIZE: u32 = 2_500;
const COLUMNS: &str = "SECUCODE,HOLDER_RANK,HOLDER_NAME,HOLDER_TYPE,HOLD_NUM,\
FREE_HOLDNUM_RATIO,NOTICE_DATE,UPDATE_DATE";

struct RangePage {
    rows: Vec<Value>,
    count: u32,
    raw_sha256: String,
    source_url: String,
}

impl InstitutionalHoldings for EastmoneyClient {
    type Error = EastmoneyError;

    fn institutional_holdings(
        &self,
        request: &InstitutionalHoldingsRequest,
    ) -> Result<DataBatch<InstitutionalHolding>, Self::Error> {
        fetch_snapshot(self, request)
    }
}

fn fetch_snapshot(
    client: &EastmoneyClient,
    request: &InstitutionalHoldingsRequest,
) -> Result<DataBatch<InstitutionalHolding>, EastmoneyError> {
    let report_date = request.report_date().as_str();
    let full_filter = format!("(END_DATE='{report_date}')(HOLDER_RANK<=10)");
    let mut full_count = fetch_count(client, report_date, &full_filter)?;
    if full_count == 0 {
        // The source has returned a transient empty under fast polling; retry
        // once behind the client's fixed pacing before declaring the report
        // unpublished.
        full_count = fetch_count(client, report_date, &full_filter)?;
    }
    if full_count == 0 {
        return Err(EastmoneyError::ReportNotPublished(format!(
            "{report_date} has no disclosed holder rows"
        )));
    }

    let mut excluded_count = 0_u32;
    for (lower, upper) in b_share_ranges().into_iter().chain(nq_ranges()) {
        let filter = range_filter(report_date, &lower, &upper);
        excluded_count = excluded_count
            .checked_add(fetch_count(client, report_date, &filter)?)
            .ok_or_else(|| {
                EastmoneyError::Protocol("institutional excluded count overflow".into())
            })?;
    }
    let expected_a = full_count.checked_sub(excluded_count).ok_or_else(|| {
        EastmoneyError::Protocol(format!(
            "institutional excluded count {excluded_count} exceeds full count {full_count}"
        ))
    })?;

    let observed_at = observed_at()?;
    let batch_id = format!("Eastmoney:institutional-holdings:{report_date}:{observed_at}");

    let requested = request.holder_types();
    let mut deduped: BTreeMap<(String, u32, String), InstitutionalHolding> = BTreeMap::new();
    let mut latest_source_at: Option<String> = None;
    let mut observed_a = 0_u32;
    for (lower, upper) in a_share_ranges() {
        let page = fetch_range(client, report_date, &lower, &upper)?;
        observed_a = observed_a.checked_add(page.count).ok_or_else(|| {
            EastmoneyError::Protocol("institutional A-share count overflow".into())
        })?;
        let source_at = page
            .rows
            .iter()
            .filter_map(|row| optional_string(row.get("UPDATE_DATE")).ok().flatten())
            .max();
        if let Some(source_at) = source_at.as_deref() {
            latest_source_at = latest_source_at.max(Some(source_at.to_owned()));
        }
        for row in &page.rows {
            let Some(record) = parse_row(
                row,
                request.report_date(),
                requested,
                &page.raw_sha256,
                &page.source_url,
                &observed_at,
                &batch_id,
            )?
            else {
                continue;
            };
            let key = (
                record_instrument_code(&record).to_owned(),
                record_rank(&record),
                record_holder_name(&record).to_owned(),
            );
            if let Some(existing) = deduped.get(&key) {
                if existing.shares() != record.shares()
                    || existing.update_date() != record.update_date()
                {
                    return Err(EastmoneyError::Protocol(format!(
                        "institutional duplicate key {}:{}:{} carries conflicting values in {lower}-{upper}",
                        key.0, key.1, key.2
                    )));
                }
                continue;
            }
            deduped.insert(key, record);
        }
    }
    if observed_a != expected_a {
        return Err(EastmoneyError::Protocol(format!(
            "institutional A-share coverage mismatch: ranges returned {observed_a}, sentinel expects {expected_a} (full {full_count} minus B/NQ {excluded_count})"
        )));
    }

    let mut records = deduped.into_values().collect::<Vec<_>>();
    records.sort_by(|left, right| {
        record_instrument_code(left)
            .cmp(record_instrument_code(right))
            .then_with(|| record_rank(left).cmp(&record_rank(right)))
            .then_with(|| record_holder_name(left).cmp(record_holder_name(right)))
    });

    let source_at = latest_source_at.map(|value| {
        let date = value.get(..10).unwrap_or(value.as_str());
        format!("{date}T00:00:00+08:00")
    });
    let mut provenance = Provenance::new("Eastmoney", observed_at)?.with_batch_id(batch_id)?;
    if let Some(source_at) = source_at {
        provenance = provenance.with_source_at(source_at)?;
    }
    Ok(DataBatch::strict(records, provenance))
}

fn parse_row(
    row: &Value,
    report_date: &IsoDate,
    requested: &[InstitutionalHolderType],
    raw_sha256: &str,
    source_url: &str,
    observed_at: &str,
    batch_id: &str,
) -> Result<Option<InstitutionalHolding>, EastmoneyError> {
    let holder_name = required_string(row, "HOLDER_NAME")?;
    let holder_type = classify_holder(&holder_name, optional_string(row.get("HOLDER_TYPE"))?);
    let Some(holder_type) = holder_type else {
        return Ok(None);
    };
    if !requested.contains(&holder_type) {
        return Ok(None);
    }

    let rank = row
        .get("HOLDER_RANK")
        .and_then(Value::as_u64)
        .ok_or_else(|| EastmoneyError::Protocol("institutional HOLDER_RANK is absent".into()))?;
    if rank > 10 {
        return Ok(None);
    }
    let rank = u32::try_from(rank)
        .map_err(|_| EastmoneyError::Protocol("institutional HOLDER_RANK overflow".into()))?;
    let rank = PositiveU32::new(rank)?;

    let shares = optional_f64(row.get("HOLD_NUM"))?
        .ok_or_else(|| EastmoneyError::Protocol("institutional HOLD_NUM is absent".into()))?;
    let shares = Quantity::new(shares)?;
    if shares.get() <= 0.0 {
        return Err(EastmoneyError::Protocol(format!(
            "institutional {holder_name} has non-positive shares"
        )));
    }

    let free_float_ratio = match optional_f64(row.get("FREE_HOLDNUM_RATIO"))? {
        Some(value) => {
            let ratio = value / 100.0;
            if !(0.0..=1.0).contains(&ratio) {
                return Err(EastmoneyError::Protocol(format!(
                    "institutional {holder_name} free-float ratio {ratio} is outside 0..=1"
                )));
            }
            Some(Ratio::decimal(ratio)?)
        }
        None => None,
    };

    let notice_date = required_string(row, "NOTICE_DATE")?;
    let update_at = required_string(row, "UPDATE_DATE")?;
    let notice_date = date_prefix(&notice_date)?;
    let update_at = date_prefix(&update_at)?;
    let record_date = IsoDate::new(notice_date)?;
    let update_date = IsoDate::new(update_at)?;
    if record_date.as_str() < report_date.as_str() {
        return Err(EastmoneyError::Protocol(format!(
            "institutional {holder_name} NOTICE_DATE precedes report_date"
        )));
    }

    let secucode = required_string(row, "SECUCODE")?;
    let (code, suffix) = secucode
        .split_once('.')
        .ok_or_else(|| EastmoneyError::Protocol("institutional SECUCODE has no suffix".into()))?;
    let exchange = match suffix.to_ascii_uppercase().as_str() {
        "SH" => Exchange::Shanghai,
        "SZ" => Exchange::Shenzhen,
        "BJ" => Exchange::Beijing,
        other => {
            return Err(EastmoneyError::Protocol(format!(
                "institutional SECUCODE suffix {other:?} is not supported"
            )))
        }
    };
    let instrument = InstrumentId::new(exchange, code, AssetClass::Equity)?;

    let revision = format!("{update_date}:{}:{}", shares.get(), &raw_sha256[..12]);
    let evidence = SourceEvidence::new(ProviderId::Eastmoney, observed_at, batch_id)?
        .with_source_at(format!("{update_date}T00:00:00+08:00"))?;

    InstitutionalHolding::new(
        report_date.clone(),
        instrument,
        NonEmptyText::new(holder_name)?,
        holder_type,
        rank,
        shares,
        free_float_ratio,
        record_date,
        NonEmptyText::new(revision)?,
        NonEmptyText::new(source_url)?,
        NonEmptyText::new(raw_sha256)?,
        evidence,
    )
    .map(Some)
    .map_err(EastmoneyError::Core)
}

fn date_prefix(value: &str) -> Result<&str, EastmoneyError> {
    if value.len() < 10 {
        return Err(EastmoneyError::Protocol(format!(
            "institutional date {value:?} is shorter than YYYY-MM-DD"
        )));
    }
    let prefix = &value[..10];
    IsoDate::new(prefix)?;
    Ok(prefix)
}

fn classify_holder(
    holder_name: &str,
    source_type: Option<String>,
) -> Option<InstitutionalHolderType> {
    let source_type = source_type.unwrap_or_default();
    if source_type == "全国社保基金" || holder_name.contains("社保") {
        Some(InstitutionalHolderType::Social)
    } else if source_type == "基本养老基金" {
        Some(InstitutionalHolderType::BasicPension)
    } else if holder_name.contains("养老金产品") {
        Some(InstitutionalHolderType::PensionProduct)
    } else {
        None
    }
}

fn fetch_range(
    client: &EastmoneyClient,
    report_date: &str,
    lower: &str,
    upper: &str,
) -> Result<RangePage, EastmoneyError> {
    let filter = range_filter(report_date, lower, upper);
    let url = query_url(
        ENDPOINT,
        &[
            ("reportName", REPORT_NAME.into()),
            ("columns", COLUMNS.into()),
            ("filter", filter),
            ("pageNumber", "1".into()),
            ("pageSize", PAGE_SIZE.to_string()),
            ("sortColumns", "SECUCODE".into()),
            ("sortTypes", "1".into()),
            ("source", "HSF10".into()),
            ("client", "PC".into()),
        ],
    );
    let bytes = client.get(
        &url,
        &[
            ("Accept", "application/json"),
            ("Referer", "https://emweb.securities.eastmoney.com/"),
        ],
    )?;
    let (rows, count) = decode_range(&bytes)?;
    if count as usize != rows.len() {
        return Err(EastmoneyError::Protocol(format!(
            "institutional range {lower}-{upper} returned {} rows but declared {count}",
            rows.len()
        )));
    }
    if rows.len() > PAGE_SIZE as usize {
        return Err(EastmoneyError::Protocol(format!(
            "institutional range {lower}-{upper} exceeds page size {PAGE_SIZE}"
        )));
    }
    Ok(RangePage {
        rows,
        count,
        raw_sha256: sha256_hex(&bytes),
        source_url: url,
    })
}

fn fetch_count(
    client: &EastmoneyClient,
    report_date: &str,
    filter: &str,
) -> Result<u32, EastmoneyError> {
    let url = query_url(
        ENDPOINT,
        &[
            ("reportName", REPORT_NAME.into()),
            ("columns", "SECUCODE".into()),
            ("filter", filter.into()),
            ("pageNumber", "1".into()),
            ("pageSize", "1".into()),
            ("sortColumns", "SECUCODE".into()),
            ("sortTypes", "1".into()),
            ("source", "HSF10".into()),
            ("client", "PC".into()),
        ],
    );
    let bytes = client.get(
        &url,
        &[
            ("Accept", "application/json"),
            ("Referer", "https://emweb.securities.eastmoney.com/"),
        ],
    )?;
    let (_, count) = decode_range(&bytes).map_err(|error| match error {
        EastmoneyError::Protocol(message) => {
            EastmoneyError::Protocol(format!("institutional count for {report_date}: {message}"))
        }
        other => other,
    })?;
    Ok(count)
}

fn decode_range(bytes: &[u8]) -> Result<(Vec<Value>, u32), EastmoneyError> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|error| EastmoneyError::Decode(error.to_string()))?;
    if root.get("success").and_then(Value::as_bool) != Some(true) {
        if root.get("code").and_then(Value::as_i64) == Some(9201) {
            return Ok((Vec::new(), 0));
        }
        let message = root
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no message");
        return Err(EastmoneyError::Protocol(format!(
            "institutional datacenter response failed: {message}"
        )));
    }
    let result = root
        .get("result")
        .ok_or_else(|| EastmoneyError::Protocol("institutional result is absent".into()))?;
    let rows = result
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            EastmoneyError::Protocol("institutional result.data is not an array".into())
        })?;
    let count = result
        .get("count")
        .and_then(Value::as_u64)
        .ok_or_else(|| EastmoneyError::Protocol("institutional result.count is absent".into()))?;
    let count = u32::try_from(count)
        .map_err(|_| EastmoneyError::Protocol("institutional result.count overflow".into()))?;
    Ok((rows, count))
}

fn range_filter(report_date: &str, lower: &str, upper: &str) -> String {
    format!(
        "(END_DATE='{report_date}')(SECUCODE>=\"{lower}\")(SECUCODE<=\"{upper}\")(HOLDER_RANK<=10)"
    )
}

fn push_blocks_sized(
    out: &mut Vec<(String, String)>,
    base: u32,
    blocks: u32,
    width: u32,
    suffix: &str,
) {
    for index in 0..blocks {
        let lower = base + index * width;
        out.push((
            format!("{lower:06}.{suffix}"),
            format!("{:06}.{suffix}", lower + width - 1),
        ));
    }
}

fn a_share_ranges() -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(80);
    push_blocks_sized(&mut out, 0, 20, 200, "SZ");
    push_blocks_sized(&mut out, 300_000, 15, 200, "SZ");
    push_blocks_sized(&mut out, 600_000, 30, 200, "SH");
    push_blocks_sized(&mut out, 688_000, 10, 200, "SH");
    push_blocks_sized(&mut out, 920_000, 5, 200, "BJ");
    out
}

fn b_share_ranges() -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(15);
    push_blocks_sized(&mut out, 200_000, 10, 200, "SZ");
    push_blocks_sized(&mut out, 900_000, 5, 200, "SH");
    out
}

/// Legacy NEEQ codes that share the top-ten-holder report but are not
/// Shanghai/Shenzhen A shares. Older periods (measured 2021Q4) carry 400xxx
/// A-share and 420xxx B-share rows; exclude both from the A-share sentinel.
fn nq_ranges() -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(10);
    push_blocks_sized(&mut out, 400_000, 5, 200, "NQ");
    push_blocks_sized(&mut out, 420_000, 5, 200, "NQ");
    out
}

fn observed_at() -> Result<String, EastmoneyError> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            EastmoneyError::Transport(format!("system clock predates Unix epoch: {error}"))
        })?
        .as_millis();
    let seconds = i64::try_from(millis / 1000)
        .map_err(|_| EastmoneyError::Protocol("observed_at seconds overflow".into()))?;
    unix_seconds_to_fixed_offset_rfc3339(seconds, 0).map_err(EastmoneyError::Core)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut output = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn record_instrument_code(record: &InstitutionalHolding) -> &str {
    record.instrument().code()
}

fn record_rank(record: &InstitutionalHolding) -> u32 {
    record.rank().get()
}

fn record_holder_name(record: &InstitutionalHolding) -> &str {
    record.holder_name().as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sha() -> String {
        "a".repeat(64)
    }

    #[test]
    fn a_share_ranges_cover_the_expected_blocks() {
        let ranges = a_share_ranges();
        assert_eq!(ranges.len(), 80);
        assert_eq!(ranges[0].0, "000000.SZ");
        assert_eq!(ranges.last().expect("last range").0, "920800.BJ");
        assert!(ranges.iter().any(|(lower, _)| lower == "302000.SZ"));
        let b = b_share_ranges();
        assert_eq!(b.len(), 15);
        assert_eq!(b[0].0, "200000.SZ");
        assert_eq!(b.last().expect("last range").0, "900800.SH");
        let nq = nq_ranges();
        assert_eq!(nq.len(), 10);
        assert_eq!(nq[0].0, "400000.NQ");
        assert_eq!(nq.last().expect("last range").0, "420800.NQ");
        // 80 A + 15 B + 10 NQ + one full-market sentinel.
        assert_eq!(ranges.len() + b.len() + nq.len() + 1, 106);
    }

    #[test]
    fn classifies_social_basic_and_pension_product() {
        assert_eq!(
            classify_holder("全国社保基金一零四组合", Some("其它".into())),
            Some(InstitutionalHolderType::Social)
        );
        assert_eq!(
            classify_holder("鹏华基金管理有限公司–社保基金1804组合", Some("其它".into())),
            Some(InstitutionalHolderType::Social)
        );
        assert_eq!(
            classify_holder("基本养老保险基金八零二组合", Some("基本养老基金".into())),
            Some(InstitutionalHolderType::BasicPension)
        );
        assert_eq!(
            classify_holder(
                "华泰优逸五号混合型养老金产品-中国银行股份有限公司",
                Some("其它".into())
            ),
            Some(InstitutionalHolderType::PensionProduct)
        );
        assert_eq!(
            classify_holder("江阴模塑集团有限公司", Some("其它".into())),
            None
        );
    }

    #[test]
    fn decodes_the_empty_response_code() {
        let bytes = "{\"success\":false,\"code\":9201,\"message\":\"返回数据为空\"}".as_bytes();
        let (rows, count) = decode_range(bytes).expect("empty page");
        assert!(rows.is_empty());
        assert_eq!(count, 0);
    }

    #[test]
    fn parses_notice_date_as_update_date_and_update_date_as_source_at() {
        let row = json!({
            "SECUCODE": "000700.SZ",
            "HOLDER_RANK": 2,
            "HOLDER_NAME": "全国社保基金一零四组合",
            "HOLDER_TYPE": "全国社保基金",
            "HOLD_NUM": 15550500,
            "FREE_HOLDNUM_RATIO": 1.693925852043,
            "NOTICE_DATE": "2026-10-30 00:00:00",
            "UPDATE_DATE": "2026-10-31 00:00:00"
        });
        let record = parse_row(
            &row,
            &IsoDate::new("2026-09-30").expect("report date"),
            &[InstitutionalHolderType::Social],
            &sha(),
            "https://example.test/query",
            "2026-12-07T08:00:00+08:00",
            "batch-1",
        )
        .expect("parse")
        .expect("record");
        assert_eq!(record.holder_type(), InstitutionalHolderType::Social);
        assert_eq!(record.rank().get(), 2);
        assert_eq!(record.shares().get(), 15_550_500.0);
        assert_eq!(record.update_date().as_str(), "2026-10-30");
        assert_eq!(
            record.evidence().source_at(),
            Some("2026-10-31T00:00:00+08:00")
        );
        assert_eq!(
            record.revision().as_str(),
            "2026-10-31:15550500:aaaaaaaaaaaa"
        );
        let ratio = record.free_float_ratio().expect("ratio").get();
        assert!((ratio - 0.01693925852043).abs() < 1e-12);
        let value = serde_json::to_value(&record).expect("serialize");
        assert!(value["free_float_ratio"].is_number());
        assert_eq!(value["update_date"], "2026-10-30");
        assert_eq!(value["evidence"]["source_at"], "2026-10-31T00:00:00+08:00");
    }

    #[test]
    fn drops_rank_above_ten() {
        let row = json!({
            "SECUCODE": "000700.SZ",
            "HOLDER_RANK": 11,
            "HOLDER_NAME": "全国社保基金一零四组合",
            "HOLDER_TYPE": "全国社保基金",
            "HOLD_NUM": 100,
            "NOTICE_DATE": "2026-10-30 00:00:00",
            "UPDATE_DATE": "2026-10-30 00:00:00"
        });
        let record = parse_row(
            &row,
            &IsoDate::new("2026-09-30").expect("report date"),
            &[InstitutionalHolderType::Social],
            &sha(),
            "https://example.test/query",
            "2026-12-07T08:00:00+08:00",
            "batch-1",
        )
        .expect("parse");
        assert!(record.is_none());
    }
}

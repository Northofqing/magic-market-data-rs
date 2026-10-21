//! Eastmoney board constituents keyed by an Eastmoney board code (`BK####`).
//!
//! Direction matters: this module answers "one board -> its instruments". The
//! reverse direction ("one instrument -> its boards") lives in
//! `board_memberships.rs` and reads the stock page name lists, a different
//! endpoint family with a different identity scheme.
//!
//! Scope: one `clist` page family (`fs=b:<BKcode>`). TDX board codes
//! (`tdx:<category>:<name>`) stay with the TDX arm; sending one here is an
//! explicit invalid request instead of a silent empty answer.
//!
//! Provenance: `clist` reports no batch-atomic source time for members (each
//! row's `f124` is a per-stock quote time), so records carry provider,
//! observed_at and batch_id without `source_at`. The board *category* is not
//! derivable from a bare BK code in one bounded call, so records carry
//! [`BoardCategory::Unknown`]; the board name does come from the board quote
//! (`f58`) and is verified against the requested code (`f57`).
//!
//! Truncation: `limit` selects a source-ordered prefix of the board. The batch
//! is strict only because `total` proves the prefix exists; a page that ends
//! before `min(total, limit)` rows is a protocol failure, never a short batch.

use std::collections::HashSet;

use magic_market_core::{
    BoardCategory, BoardConstituentProvider, BoardConstituentRequest, BoardMembership, DataBatch,
    InstrumentId, NonEmptyText,
};
use serde_json::Value;

use crate::mapping::required_string;
use crate::{instrument_from_market, query_url, BatchContext, EastmoneyClient, EastmoneyError};

/// Repository admission for the exact Eastmoney `BK####` constituent scope.
pub const BOARD_CONSTITUENTS_EASTMONEY_ADMITTED: bool = true;

/// Upper bound for one constituent request; the largest real board
/// (融资融券) is under this and pages are fetched at [`PAGE_SIZE`].
pub const MAX_EASTMONEY_BOARD_CONSTITUENTS: u32 = 4_000;

const PAGE_SIZE: u32 = 100;
const MAX_PAGES: u32 = 100;
const CONSTITUENTS_ENDPOINT: &str = "https://push2.eastmoney.com/api/qt/clist/get";
const BOARD_QUOTE_ENDPOINT: &str = "https://push2.eastmoney.com/api/qt/stock/get";
const BATCH_FAMILY: &str = "board-constituents";
const BOARD_CODE_HINT: &str =
    "Eastmoney board constituents accept an Eastmoney BK#### board code, not a tdx:<category>:<name> code";

struct ConstituentPage {
    total: u64,
    rows: Vec<(String, i64)>,
}

impl BoardConstituentProvider for EastmoneyClient {
    type Error = EastmoneyError;

    fn board_constituents(
        &self,
        request: &BoardConstituentRequest,
    ) -> Result<DataBatch<BoardMembership>, Self::Error> {
        if !BOARD_CONSTITUENTS_EASTMONEY_ADMITTED {
            return Err(EastmoneyError::Unsupported(
                "Eastmoney board constituents remain diagnostic until bounded live evidence passes"
                    .into(),
            ));
        }
        let board_code = normalize_board_code(request.board_code().as_str())?;
        let limit = request.limit().get();
        if limit > MAX_EASTMONEY_BOARD_CONSTITUENTS {
            return Err(EastmoneyError::InvalidRequest(format!(
                "Eastmoney board constituents accept at most {MAX_EASTMONEY_BOARD_CONSTITUENTS} instruments"
            )));
        }
        let board_name = self.board_name(&board_code)?;
        let (instruments, _total) = collect_constituents(&board_code, limit, |page, pz| {
            self.constituent_page(&board_code, page, pz)
        })?;
        let context = BatchContext::new(BATCH_FAMILY, None)?;
        let evidence = context.evidence()?;
        let records = instruments
            .into_iter()
            .map(|instrument| {
                Ok(BoardMembership {
                    instrument,
                    board_code: NonEmptyText::new(board_code.clone())?,
                    board_name: NonEmptyText::new(board_name.clone())?,
                    category: BoardCategory::Unknown,
                    evidence: evidence.clone(),
                })
            })
            .collect::<Result<Vec<_>, EastmoneyError>>()?;
        context.finish(records)
    }
}

impl EastmoneyClient {
    fn constituent_page(
        &self,
        board_code: &str,
        page: u32,
        page_size: u32,
    ) -> Result<Vec<u8>, EastmoneyError> {
        let url = query_url(
            CONSTITUENTS_ENDPOINT,
            &[
                ("pn", page.to_string()),
                ("pz", page_size.to_string()),
                ("po", "1".into()),
                ("np", "1".into()),
                ("fltt", "2".into()),
                ("invt", "2".into()),
                ("fs", format!("b:{board_code}")),
                ("fields", "f12,f13,f14".into()),
            ],
        );
        self.get(
            &url,
            &[
                ("Accept", "application/json"),
                ("Referer", "https://data.eastmoney.com/"),
            ],
        )
    }

    fn board_name(&self, board_code: &str) -> Result<String, EastmoneyError> {
        let url = query_url(
            BOARD_QUOTE_ENDPOINT,
            &[
                ("secid", format!("90.{board_code}")),
                ("fields", "f57,f58".into()),
                ("fltt", "2".into()),
                ("invt", "2".into()),
            ],
        );
        let bytes = self.get(
            &url,
            &[
                ("Accept", "application/json"),
                ("Referer", "https://quote.eastmoney.com/"),
            ],
        )?;
        parse_board_name(&bytes, board_code)
    }
}

fn normalize_board_code(raw: &str) -> Result<String, EastmoneyError> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("eastmoney:")
        .or_else(|| trimmed.strip_prefix("EASTMONEY:"))
        .unwrap_or(trimmed)
        .trim();
    let upper = stripped.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let valid =
        bytes.len() == 6 && upper.starts_with("BK") && bytes[2..].iter().all(u8::is_ascii_digit);
    if !valid {
        return Err(EastmoneyError::InvalidRequest(format!(
            "{BOARD_CODE_HINT}; got {raw:?}"
        )));
    }
    Ok(upper)
}

fn parse_board_name(bytes: &[u8], board_code: &str) -> Result<String, EastmoneyError> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|error| EastmoneyError::Decode(error.to_string()))?;
    let rc = root.get("rc").and_then(Value::as_i64);
    if rc != Some(0) {
        // 100/102 are the "no such board" answers of the quote and list
        // endpoints; a missing code is a caller error, not a source failure.
        if root.get("data").is_none_or(Value::is_null) {
            return Err(EastmoneyError::InvalidRequest(format!(
                "unknown Eastmoney board code {board_code} (rc={})",
                root.get("rc").unwrap_or(&Value::Null)
            )));
        }
        return Err(EastmoneyError::Protocol(format!(
            "board-quote endpoint returned rc={} for {board_code}",
            root.get("rc").unwrap_or(&Value::Null)
        )));
    }
    let data = root
        .get("data")
        .filter(|value| !value.is_null())
        .ok_or_else(|| {
            EastmoneyError::Protocol(format!("board-quote data is null for {board_code}"))
        })?;
    let served = data
        .get("f57")
        .and_then(Value::as_str)
        .ok_or_else(|| EastmoneyError::Protocol("board-quote f57 is missing".into()))?;
    if !served.eq_ignore_ascii_case(board_code) {
        return Err(EastmoneyError::Protocol(format!(
            "board-quote source code {served} does not match requested {board_code}"
        )));
    }
    let name = data
        .get("f58")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "-")
        .ok_or_else(|| {
            EastmoneyError::Protocol(format!("board-quote f58 is missing for {board_code}"))
        })?;
    Ok(name.to_owned())
}

fn collect_constituents<F>(
    board_code: &str,
    limit: u32,
    mut fetch: F,
) -> Result<(Vec<InstrumentId>, u64), EastmoneyError>
where
    F: FnMut(u32, u32) -> Result<Vec<u8>, EastmoneyError>,
{
    let mut instruments: Vec<InstrumentId> = Vec::new();
    let mut seen = HashSet::new();
    let mut total: Option<u64> = None;
    let mut page = 1_u32;
    while instruments.len() < limit as usize
        && (instruments.len() as u64) < total.unwrap_or(u64::MAX)
    {
        if page > MAX_PAGES {
            return Err(EastmoneyError::Protocol(format!(
                "Eastmoney board {board_code} pagination exceeded {MAX_PAGES} pages"
            )));
        }
        let pz = PAGE_SIZE.min(limit - instruments.len() as u32);
        let parsed = parse_constituent_page(&fetch(page, pz)?, board_code)?;
        match total {
            Some(expected) if expected != parsed.total => {
                return Err(EastmoneyError::Protocol(format!(
                    "Eastmoney board {board_code} total changed between pages: {expected} -> {}",
                    parsed.total
                )));
            }
            Some(_) => {}
            None => total = Some(parsed.total),
        }
        if parsed.rows.is_empty() {
            break;
        }
        for (code, market) in parsed.rows {
            let instrument = instrument_from_market(&code, market)?;
            let key = format!("{:?}:{}", instrument.exchange(), instrument.code());
            if !seen.insert(key) {
                return Err(EastmoneyError::Protocol(format!(
                    "Eastmoney board {board_code} repeated constituent {}",
                    instrument.code()
                )));
            }
            instruments.push(instrument);
            if instruments.len() >= limit as usize {
                break;
            }
        }
        if (instruments.len() as u64) >= total.unwrap_or(0) {
            break;
        }
        page += 1;
    }
    let total = total.ok_or_else(|| {
        EastmoneyError::Protocol(format!("Eastmoney board {board_code} returned no page"))
    })?;
    let expected = total.min(u64::from(limit));
    if instruments.len() as u64 != expected {
        return Err(EastmoneyError::Protocol(format!(
            "Eastmoney board {board_code} returned {} of {expected} expected constituents",
            instruments.len()
        )));
    }
    Ok((instruments, total))
}

fn parse_constituent_page(
    bytes: &[u8],
    board_code: &str,
) -> Result<ConstituentPage, EastmoneyError> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|error| EastmoneyError::Decode(error.to_string()))?;
    let rc = root.get("rc").and_then(Value::as_i64);
    if rc != Some(0) {
        if rc == Some(102) {
            return Err(EastmoneyError::InvalidRequest(format!(
                "unknown Eastmoney board code {board_code}"
            )));
        }
        return Err(EastmoneyError::Protocol(format!(
            "board-constituent endpoint returned rc={} for {board_code}",
            root.get("rc").unwrap_or(&Value::Null)
        )));
    }
    let data = root
        .get("data")
        .filter(|value| !value.is_null())
        .ok_or_else(|| {
            EastmoneyError::Protocol(format!("board-constituent data is null for {board_code}"))
        })?;
    let total = data.get("total").and_then(Value::as_u64).ok_or_else(|| {
        EastmoneyError::Protocol(format!(
            "board-constituent total is missing for {board_code}"
        ))
    })?;
    let rows = constituent_rows(data.get("diff"), board_code)?;
    Ok(ConstituentPage { total, rows })
}

fn constituent_rows(
    value: Option<&Value>,
    board_code: &str,
) -> Result<Vec<(String, i64)>, EastmoneyError> {
    let mut out = Vec::new();
    match value {
        Some(Value::Array(rows)) => {
            for row in rows {
                out.push(parse_constituent_row(row, board_code)?);
            }
        }
        Some(Value::Object(map)) => {
            let mut keys = map.keys().collect::<Vec<_>>();
            keys.sort_by_key(|key| key.parse::<u64>().unwrap_or(u64::MAX));
            for key in keys {
                out.push(parse_constituent_row(&map[key], board_code)?);
            }
        }
        None | Some(Value::Null) => {}
        Some(_) => {
            return Err(EastmoneyError::Protocol(format!(
                "board-constituent data.diff is not a row collection for {board_code}"
            )));
        }
    }
    Ok(out)
}

fn parse_constituent_row(row: &Value, board_code: &str) -> Result<(String, i64), EastmoneyError> {
    let code = required_string(row, "f12")?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(EastmoneyError::Protocol(format!(
            "board {board_code} exposes non A-share constituent code {code:?}"
        )));
    }
    let market = row.get("f13").and_then(Value::as_i64).ok_or_else(|| {
        EastmoneyError::Protocol(format!(
            "board {board_code} constituent {code} has no f13 market"
        ))
    })?;
    Ok((code, market))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_json(total: u64, rows: &[(&str, i64)]) -> Vec<u8> {
        let diff = rows
            .iter()
            .map(|(code, market)| format!(r#"{{"f12":"{code}","f13":{market},"f14":"x"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"rc":0,"data":{{"total":{total},"diff":[{diff}]}}}}"#).into_bytes()
    }

    #[test]
    fn accepts_bk_codes_and_rejects_tdx_codes() {
        assert_eq!(normalize_board_code("bk1512").unwrap(), "BK1512");
        assert_eq!(normalize_board_code(" BK1512 ").unwrap(), "BK1512");
        assert_eq!(normalize_board_code("eastmoney:BK1512").unwrap(), "BK1512");
        for bad in [
            "tdx:industry:融资融券",
            "BK151",
            "BK15120",
            "1512",
            "BK151A",
        ] {
            assert!(
                matches!(
                    normalize_board_code(bad),
                    Err(EastmoneyError::InvalidRequest(_))
                ),
                "{bad} must be rejected"
            );
        }
    }

    #[test]
    fn parses_total_and_rows() {
        let page = parse_constituent_page(&page_json(2, &[("600000", 1), ("000001", 0)]), "BK1512")
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.rows, vec![("600000".into(), 1), ("000001".into(), 0)]);
    }

    #[test]
    fn unknown_board_in_quote_is_invalid_request() {
        let body = br#"{"rc":100,"data":null}"#;
        assert!(matches!(
            parse_board_name(body, "BK9999"),
            Err(EastmoneyError::InvalidRequest(_))
        ));
    }

    #[test]
    fn unknown_board_code_is_invalid_request() {
        let body = br#"{"rc":102,"data":null}"#;
        assert!(matches!(
            parse_constituent_page(body, "BK9999"),
            Err(EastmoneyError::InvalidRequest(_))
        ));
    }

    #[test]
    fn null_data_is_a_protocol_failure() {
        let body = br#"{"rc":0,"data":null}"#;
        assert!(matches!(
            parse_constituent_page(body, "BK1512"),
            Err(EastmoneyError::Protocol(_))
        ));
    }

    #[test]
    fn non_a_share_row_is_rejected() {
        // The row is structurally a six-digit code, so the rejection has to come
        // from the instrument mapping, not from the page parser.
        let body = page_json(1, &[("700001", 1)]);
        let error = collect_constituents("BK1512", 1, |_, _| Ok(body.clone())).unwrap_err();
        assert!(matches!(error, EastmoneyError::Protocol(_)));
    }

    #[test]
    fn pagination_collects_until_total() {
        let pages = [
            page_json(3, &[("600000", 1), ("000001", 0)]),
            page_json(3, &[("920171", 0)]),
        ];
        let mut index = 0;
        let (instruments, total) = collect_constituents("BK1512", 10, |_, _| {
            let page = pages[index].clone();
            index += 1;
            Ok(page)
        })
        .unwrap();
        assert_eq!(total, 3);
        assert_eq!(
            instruments.iter().map(|i| i.code()).collect::<Vec<_>>(),
            vec!["600000", "000001", "920171"]
        );
    }

    #[test]
    fn caller_limit_truncates_but_never_short_reads() {
        let mut index = 0;
        let (instruments, total) = collect_constituents("BK1512", 2, |_, _| {
            index += 1;
            Ok(page_json(5, &[("600000", 1), ("000001", 0)]))
        })
        .unwrap();
        assert_eq!(total, 5);
        assert_eq!(instruments.len(), 2);
        assert_eq!(index, 1);
    }

    #[test]
    fn short_page_before_total_is_a_protocol_failure() {
        let mut index = 0;
        let error = collect_constituents("BK1512", 5, |_, _| {
            index += 1;
            Ok(page_json(5, &[("600000", 1)]))
        })
        .unwrap_err();
        assert!(matches!(error, EastmoneyError::Protocol(_)));
    }

    #[test]
    fn changing_total_between_pages_is_a_protocol_failure() {
        let pages = [
            page_json(3, &[("600000", 1), ("000001", 0)]),
            page_json(4, &[("920171", 0)]),
        ];
        let mut index = 0;
        let error = collect_constituents("BK1512", 10, |_, _| {
            let page = pages[index].clone();
            index += 1;
            Ok(page)
        })
        .unwrap_err();
        assert!(matches!(error, EastmoneyError::Protocol(_)));
    }

    #[test]
    fn duplicate_constituent_is_a_protocol_failure() {
        let pages = [
            page_json(3, &[("600000", 1), ("000001", 0)]),
            page_json(3, &[("600000", 1)]),
        ];
        let mut index = 0;
        let error = collect_constituents("BK1512", 10, |_, _| {
            let page = pages[index].clone();
            index += 1;
            Ok(page)
        })
        .unwrap_err();
        assert!(matches!(error, EastmoneyError::Protocol(_)));
    }
}

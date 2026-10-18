//! Eastmoney stock-page board membership (industry, concept and region names).
//!
//! The stock page exposes three name lists rather than board codes:
//! `f127` industry, `f129` comma-separated concepts and `f128` region. The
//! served identity is therefore provider-scoped by exact source name, matching
//! the TDX name-scoped board identities. Joining with `BoardFlows` is exact
//! because both families read the same Eastmoney board names.

use std::collections::HashSet;

use magic_market_core::{
    BoardCategory, BoardMembership, BoardMembershipProvider, DataBatch, InstrumentId, NonEmptyText,
};
use serde_json::Value;

use crate::{query_url, secid, validate_instrument, BatchContext, EastmoneyClient, EastmoneyError};

/// Repository admission for the exact Eastmoney stock-page board-name scope.
pub const BOARD_MEMBERSHIPS_EASTMONEY_ADMITTED: bool = true;

/// Eastmoney is queried once per instrument; this is not a file snapshot.
pub const MAX_EASTMONEY_BOARD_MEMBERSHIP_INSTRUMENTS: usize = 50;

const ENDPOINT: &str = "https://push2.eastmoney.com/api/qt/stock/get";
const FIELDS: &str = "f57,f58,f127,f128,f129";
const BATCH_FAMILY: &str = "board-memberships";

impl BoardMembershipProvider for EastmoneyClient {
    type Error = EastmoneyError;

    fn board_memberships(
        &self,
        instruments: &[InstrumentId],
    ) -> Result<DataBatch<BoardMembership>, Self::Error> {
        if !BOARD_MEMBERSHIPS_EASTMONEY_ADMITTED {
            return Err(EastmoneyError::Unsupported(
                "Eastmoney board memberships remain diagnostic until bounded live evidence passes"
                    .into(),
            ));
        }
        validate_instruments(instruments)?;
        let context = BatchContext::new(BATCH_FAMILY, None)?;
        let evidence = context.evidence()?;
        let mut records = Vec::new();
        for instrument in instruments {
            let id = secid(instrument)?;
            let url = query_url(
                ENDPOINT,
                &[
                    ("secid", id),
                    ("fields", FIELDS.into()),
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
            for (category, name) in parse_stock_board_memberships(&bytes, instrument)? {
                records.push(BoardMembership {
                    instrument: instrument.clone(),
                    board_code: NonEmptyText::new(board_identity(category, &name))?,
                    board_name: NonEmptyText::new(name)?,
                    category,
                    evidence: evidence.clone(),
                });
            }
        }
        context.finish(records)
    }
}

pub(crate) fn validate_instruments(instruments: &[InstrumentId]) -> Result<(), EastmoneyError> {
    if instruments.is_empty() {
        return Err(EastmoneyError::InvalidRequest(
            "board-membership instruments must not be empty".into(),
        ));
    }
    if instruments.len() > MAX_EASTMONEY_BOARD_MEMBERSHIP_INSTRUMENTS {
        return Err(EastmoneyError::InvalidRequest(format!(
            "Eastmoney board memberships accept at most {MAX_EASTMONEY_BOARD_MEMBERSHIP_INSTRUMENTS} instruments"
        )));
    }
    let mut seen = HashSet::new();
    for instrument in instruments {
        validate_instrument(instrument)?;
        let key = format!("{:?}:{}", instrument.exchange(), instrument.code());
        if !seen.insert(key) {
            return Err(EastmoneyError::InvalidRequest(format!(
                "duplicate board-membership instrument {}",
                instrument.code()
            )));
        }
    }
    Ok(())
}

pub(crate) fn parse_stock_board_memberships(
    bytes: &[u8],
    instrument: &InstrumentId,
) -> Result<Vec<(BoardCategory, String)>, EastmoneyError> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|error| EastmoneyError::Decode(error.to_string()))?;
    if root.get("rc").and_then(Value::as_i64) != Some(0) {
        return Err(EastmoneyError::Protocol(format!(
            "board-membership endpoint returned rc={}",
            root.get("rc").unwrap_or(&Value::Null)
        )));
    }
    let data = root
        .get("data")
        .ok_or_else(|| EastmoneyError::Protocol("board-membership data is missing".into()))?;
    if data.is_null() {
        return Err(EastmoneyError::Protocol(format!(
            "board-membership data is null for {}",
            instrument.code()
        )));
    }
    let code = data
        .get("f57")
        .and_then(Value::as_str)
        .ok_or_else(|| EastmoneyError::Protocol("board-membership f57 is missing".into()))?;
    if code != instrument.code() {
        return Err(EastmoneyError::Protocol(format!(
            "board-membership source code {code} does not match requested {}",
            instrument.code()
        )));
    }
    let mut out = Vec::new();
    push_name(
        &mut out,
        BoardCategory::Industry,
        data.get("f127").and_then(Value::as_str),
    );
    if let Some(value) = data.get("f129").and_then(Value::as_str) {
        for name in value.split(',') {
            push_name(&mut out, BoardCategory::Concept, Some(name));
        }
    }
    push_name(
        &mut out,
        BoardCategory::Region,
        data.get("f128").and_then(Value::as_str),
    );
    if out.is_empty() {
        return Err(EastmoneyError::Protocol(format!(
            "Eastmoney stock page exposes no board membership for {}",
            instrument.code()
        )));
    }
    Ok(out)
}

fn push_name(out: &mut Vec<(BoardCategory, String)>, category: BoardCategory, name: Option<&str>) {
    let Some(name) = name else { return };
    let name = name.trim();
    if name.is_empty() || name == "-" || name == "\u{2014}" {
        return;
    }
    if out.iter().any(|(existing_category, existing_name)| {
        *existing_category == category && existing_name == name
    }) {
        return;
    }
    out.push((category, name.to_owned()));
}

pub(crate) fn board_identity(category: BoardCategory, name: &str) -> String {
    let prefix = match category {
        BoardCategory::Industry => "industry",
        BoardCategory::Concept => "concept",
        BoardCategory::Region => "region",
        BoardCategory::Unknown => "unknown",
    };
    format!("eastmoney:{prefix}:{name}")
}

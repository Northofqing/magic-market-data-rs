use crate::{
    DataBatch, FiniteNumber, InstrumentId, IsoDate, Money, NonEmptyText, PositiveU32, Price,
    Quantity, Ratio, SourceEvidence, SourcedRecord,
};
use serde::{de, Deserialize, Deserializer, Serialize};
use std::collections::HashSet;

use crate::BoardCategory;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowInterval {
    Minute1,
    Day1,
    Day5,
    Day10,
    Day120,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowScope {
    Instrument(InstrumentId),
    Board {
        code: NonEmptyText,
        name: NonEmptyText,
        category: BoardCategory,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FundFlowPoint {
    pub scope: FlowScope,
    pub interval: FlowInterval,
    pub period_at: NonEmptyText,
    pub main_net: Option<Money>,
    pub main_ratio: Option<Ratio>,
    pub super_large_net: Option<Money>,
    pub large_net: Option<Money>,
    pub medium_net: Option<Money>,
    pub small_net: Option<Money>,
    pub evidence: SourceEvidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardFlow {
    pub board_code: NonEmptyText,
    pub board_name: NonEmptyText,
    pub category: BoardCategory,
    pub interval: FlowInterval,
    pub rank: PositiveU32,
    pub return_ratio: Option<Ratio>,
    pub main_net: Option<Money>,
    pub super_large_net: Option<Money>,
    pub large_net: Option<Money>,
    pub medium_net: Option<Money>,
    pub small_net: Option<Money>,
    pub leader_instrument: Option<InstrumentId>,
    pub leader_name: Option<NonEmptyText>,
    pub leader_return_ratio: Option<Ratio>,
    pub evidence: SourceEvidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginBalance {
    pub instrument: InstrumentId,
    pub trading_date: IsoDate,
    pub financing_balance: Option<Money>,
    pub financing_buy: Option<Money>,
    pub financing_repayment: Option<Money>,
    pub securities_lending_balance: Option<Money>,
    pub securities_lending_sell: Option<Quantity>,
    pub securities_lending_repayment: Option<Quantity>,
    pub total_balance: Option<Money>,
    pub evidence: SourceEvidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockTrade {
    pub instrument: InstrumentId,
    pub trading_date: IsoDate,
    pub traded_at: Option<NonEmptyText>,
    pub price: Price,
    pub close_price: Option<Price>,
    pub premium_ratio: Option<Ratio>,
    pub volume: Quantity,
    pub amount: Option<Money>,
    pub buyer: Option<NonEmptyText>,
    pub seller: Option<NonEmptyText>,
    pub evidence: SourceEvidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HolderCount {
    pub instrument: InstrumentId,
    pub report_date: IsoDate,
    pub holders: Quantity,
    pub holder_change: Option<FiniteNumber>,
    pub change_ratio: Option<Ratio>,
    pub average_shares_per_holder: Option<Quantity>,
    pub evidence: SourceEvidence,
}

fn serialize_optional_decimal_ratio<S>(
    value: &Option<Ratio>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match value {
        Some(ratio) => serializer.serialize_f64(ratio.get()),
        None => serializer.serialize_none(),
    }
}

/// Holder family admitted by the institutional top-ten circulating-holder op.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstitutionalHolderType {
    Social,
    BasicPension,
    PensionProduct,
}

/// Version of the server-side name/type rule that classifies a holder into
/// [`InstitutionalHolderType`]. Bump it whenever the rule changes.
pub const INSTITUTIONAL_HOLDER_TYPE_RULE_VERSION: &str = "holder-type-v1";

/// One top-ten circulating-shareholder row for an institutional holder.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InstitutionalHolding {
    report_date: IsoDate,
    instrument: InstrumentId,
    holder_name: NonEmptyText,
    holder_type: InstitutionalHolderType,
    holder_type_rule_version: NonEmptyText,
    rank: PositiveU32,
    shares: Quantity,
    #[serde(serialize_with = "serialize_optional_decimal_ratio")]
    free_float_ratio: Option<Ratio>,
    update_date: IsoDate,
    revision: NonEmptyText,
    source_url: NonEmptyText,
    raw_sha256: NonEmptyText,
    evidence: SourceEvidence,
}

impl InstitutionalHolding {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        report_date: IsoDate,
        instrument: InstrumentId,
        holder_name: NonEmptyText,
        holder_type: InstitutionalHolderType,
        rank: PositiveU32,
        shares: Quantity,
        free_float_ratio: Option<Ratio>,
        update_date: IsoDate,
        revision: NonEmptyText,
        source_url: NonEmptyText,
        raw_sha256: NonEmptyText,
        evidence: SourceEvidence,
    ) -> Result<Self, crate::CoreError> {
        if rank.get() > 10 {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holding rank must be in 1..=10".into(),
            ));
        }
        if shares.get() <= 0.0 {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holding shares must be positive".into(),
            ));
        }
        if update_date.as_str() < report_date.as_str() {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holding update_date must not precede report_date".into(),
            ));
        }
        let hash = raw_sha256.as_str();
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holding raw_sha256 must be 64 lowercase hex characters".into(),
            ));
        }
        if evidence.source_at().is_none() {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holding evidence requires source_at".into(),
            ));
        }
        Ok(Self {
            report_date,
            instrument,
            holder_name,
            holder_type,
            holder_type_rule_version: NonEmptyText::new(INSTITUTIONAL_HOLDER_TYPE_RULE_VERSION)?,
            rank,
            shares,
            free_float_ratio,
            update_date,
            revision,
            source_url,
            raw_sha256,
            evidence,
        })
    }

    pub fn report_date(&self) -> &IsoDate {
        &self.report_date
    }

    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    pub fn holder_name(&self) -> &NonEmptyText {
        &self.holder_name
    }

    pub fn holder_type(&self) -> InstitutionalHolderType {
        self.holder_type
    }

    pub fn holder_type_rule_version(&self) -> &NonEmptyText {
        &self.holder_type_rule_version
    }

    pub fn rank(&self) -> PositiveU32 {
        self.rank
    }

    pub fn shares(&self) -> Quantity {
        self.shares
    }

    pub fn free_float_ratio(&self) -> Option<Ratio> {
        self.free_float_ratio
    }

    pub fn update_date(&self) -> &IsoDate {
        &self.update_date
    }

    pub fn revision(&self) -> &NonEmptyText {
        &self.revision
    }

    pub fn source_url(&self) -> &NonEmptyText {
        &self.source_url
    }

    pub fn raw_sha256(&self) -> &NonEmptyText {
        &self.raw_sha256
    }

    pub fn evidence(&self) -> &SourceEvidence {
        &self.evidence
    }
}

impl SourcedRecord for InstitutionalHolding {
    fn provider_id(&self) -> crate::ProviderId {
        self.evidence.provider()
    }

    fn evidence_batch_id(&self) -> &str {
        self.evidence.batch_id()
    }

    fn evidence_source_at(&self) -> Option<&str> {
        self.evidence.source_at()
    }

    fn evidence_observed_at(&self) -> Option<&str> {
        Some(self.evidence.observed_at())
    }
}

/// Bounded market-level request for one report period's institutional holdings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstitutionalHoldingsRequest {
    report_date: IsoDate,
    holder_types: Vec<InstitutionalHolderType>,
}

impl InstitutionalHoldingsRequest {
    pub fn new(
        report_date: IsoDate,
        holder_types: Vec<InstitutionalHolderType>,
    ) -> Result<Self, crate::CoreError> {
        if !matches!(
            &report_date.as_str()[5..],
            "03-31" | "06-30" | "09-30" | "12-31"
        ) {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holdings report_date must be a quarter end".into(),
            ));
        }
        if holder_types.is_empty() {
            return Err(crate::CoreError::InvalidRequest(
                "institutional holdings holder_types must not be empty".into(),
            ));
        }
        let mut seen = HashSet::with_capacity(holder_types.len());
        for holder_type in &holder_types {
            if !seen.insert(*holder_type) {
                return Err(crate::CoreError::InvalidRequest(
                    "institutional holdings holder_types must be unique".into(),
                ));
            }
        }
        Ok(Self {
            report_date,
            holder_types,
        })
    }

    pub fn report_date(&self) -> &IsoDate {
        &self.report_date
    }

    pub fn holder_types(&self) -> &[InstitutionalHolderType] {
        &self.holder_types
    }
}

#[derive(Deserialize)]
struct InstitutionalHoldingsRequestWire {
    report_date: IsoDate,
    holder_types: Vec<InstitutionalHolderType>,
}

impl<'de> Deserialize<'de> for InstitutionalHoldingsRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = InstitutionalHoldingsRequestWire::deserialize(deserializer)?;
        Self::new(wire.report_date, wire.holder_types).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockupEvent {
    pub instrument: InstrumentId,
    pub listing_date: IsoDate,
    pub share_type: NonEmptyText,
    pub shares: Quantity,
    pub able_shares: Option<Quantity>,
    pub free_float_ratio: Option<Ratio>,
    pub market_value: Option<Money>,
    pub evidence: SourceEvidence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DividendPlan {
    pub instrument: InstrumentId,
    pub report_date: IsoDate,
    pub ex_dividend_date: Option<IsoDate>,
    pub state: NonEmptyText,
    pub cash_per_ten: Option<FiniteNumber>,
    pub bonus_per_ten: Option<FiniteNumber>,
    pub transfer_per_ten: Option<FiniteNumber>,
    pub allotment_per_ten: Option<FiniteNumber>,
    pub reduction_ratio: Option<Ratio>,
    pub evidence: SourceEvidence,
}

/// Stock Connect northbound venue whose daily statistics are being requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NorthboundChannel {
    Shanghai,
    Shenzhen,
}

/// Daily quota balance as published by the source.
///
/// HKEX stopped publishing a meaningful quota balance in the historical-daily
/// JavaScript and emits a sentinel instead. `Unavailable` preserves that
/// distinction without relabeling turnover as net inflow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum NorthboundQuotaBalance {
    Amount(Money),
    Unavailable,
}

impl<'de> Deserialize<'de> for NorthboundQuotaBalance {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        enum Wire {
            Amount(Money),
            Unavailable,
        }

        match Wire::deserialize(deserializer)? {
            Wire::Amount(amount) if amount.get() < 0.0 => Err(de::Error::custom(
                "northbound quota balance must be non-negative",
            )),
            Wire::Amount(amount) => Ok(Self::Amount(amount)),
            Wire::Unavailable => Ok(Self::Unavailable),
        }
    }
}

/// One source-ranked security in a northbound daily Top 10 turnover table.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NorthboundTopTurnover {
    rank: PositiveU32,
    instrument: InstrumentId,
    name: NonEmptyText,
    total_turnover: Money,
}

impl NorthboundTopTurnover {
    pub fn new(
        rank: PositiveU32,
        instrument: InstrumentId,
        name: NonEmptyText,
        total_turnover: Money,
    ) -> Result<Self, crate::CoreError> {
        if rank.get() > 10 {
            return Err(crate::CoreError::InvalidRequest(
                "northbound top-turnover rank must be at most 10".into(),
            ));
        }
        if !matches!(
            instrument.asset_class(),
            crate::AssetClass::Equity | crate::AssetClass::Fund
        ) {
            return Err(crate::CoreError::InvalidRequest(
                "northbound top-turnover instrument must be an equity or fund".into(),
            ));
        }
        if total_turnover.get() < 0.0 {
            return Err(crate::CoreError::InvalidValue {
                field: "northbound_top_turnover",
                value: total_turnover.get().to_string(),
                reason: "must be non-negative",
            });
        }
        Ok(Self {
            rank,
            instrument,
            name,
            total_turnover,
        })
    }

    pub fn rank(&self) -> PositiveU32 {
        self.rank
    }

    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    pub fn name(&self) -> &NonEmptyText {
        &self.name
    }

    pub fn total_turnover(&self) -> Money {
        self.total_turnover
    }
}

#[derive(Deserialize)]
struct NorthboundTopTurnoverWire {
    rank: PositiveU32,
    instrument: InstrumentId,
    name: NonEmptyText,
    total_turnover: Money,
}

impl<'de> Deserialize<'de> for NorthboundTopTurnover {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = NorthboundTopTurnoverWire::deserialize(deserializer)?;
        Self::new(wire.rank, wire.instrument, wire.name, wire.total_turnover)
            .map_err(de::Error::custom)
    }
}

/// One lossless official northbound daily-statistics record.
///
/// Money values use base CNY. Providers must convert source summary values
/// expressed in RMB millions exactly once before constructing this record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NorthboundDailyStat {
    trading_date: IsoDate,
    channel: NorthboundChannel,
    total_turnover: Money,
    total_trade_count: Quantity,
    quota_balance: NorthboundQuotaBalance,
    etf_turnover: Money,
    top_turnover: Vec<NorthboundTopTurnover>,
    evidence: SourceEvidence,
}

impl NorthboundDailyStat {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        trading_date: IsoDate,
        channel: NorthboundChannel,
        total_turnover: Money,
        total_trade_count: Quantity,
        quota_balance: NorthboundQuotaBalance,
        etf_turnover: Money,
        top_turnover: Vec<NorthboundTopTurnover>,
        evidence: SourceEvidence,
    ) -> Result<Self, crate::CoreError> {
        if total_turnover.get() < 0.0 {
            return Err(crate::CoreError::InvalidValue {
                field: "northbound_total_turnover",
                value: total_turnover.get().to_string(),
                reason: "must be non-negative",
            });
        }
        if total_trade_count.get().fract() != 0.0 {
            return Err(crate::CoreError::InvalidValue {
                field: "northbound_total_trade_count",
                value: total_trade_count.get().to_string(),
                reason: "must be an integer count",
            });
        }
        if etf_turnover.get() < 0.0 {
            return Err(crate::CoreError::InvalidValue {
                field: "northbound_etf_turnover",
                value: etf_turnover.get().to_string(),
                reason: "must be non-negative",
            });
        }
        if let NorthboundQuotaBalance::Amount(amount) = quota_balance {
            if amount.get() < 0.0 {
                return Err(crate::CoreError::InvalidValue {
                    field: "northbound_quota_balance",
                    value: amount.get().to_string(),
                    reason: "must be non-negative",
                });
            }
        }
        if top_turnover.len() != 10 {
            return Err(crate::CoreError::InvalidRequest(
                "northbound daily statistics require exactly 10 ranked securities".into(),
            ));
        }
        let expected_exchange = match channel {
            NorthboundChannel::Shanghai => crate::Exchange::Shanghai,
            NorthboundChannel::Shenzhen => crate::Exchange::Shenzhen,
        };
        let mut instruments = HashSet::with_capacity(top_turnover.len());
        for (index, entry) in top_turnover.iter().enumerate() {
            let expected_rank = u32::try_from(index + 1).map_err(|_| {
                crate::CoreError::InvalidRequest("northbound top-turnover index exceeds u32".into())
            })?;
            if entry.rank().get() != expected_rank {
                return Err(crate::CoreError::InvalidRequest(
                    "northbound top-turnover ranks must be ordered 1 through 10".into(),
                ));
            }
            if entry.instrument().exchange() != expected_exchange {
                return Err(crate::CoreError::InvalidRequest(
                    "northbound top-turnover exchange does not match channel".into(),
                ));
            }
            if !instruments.insert(entry.instrument().clone()) {
                return Err(crate::CoreError::InvalidRequest(
                    "northbound top-turnover instruments must be unique".into(),
                ));
            }
        }
        let source_at = evidence.source_at().ok_or_else(|| {
            crate::CoreError::InvalidRequest(
                "northbound daily evidence must include source_at".into(),
            )
        })?;
        let source_date_text = source_at.get(..10).ok_or_else(|| {
            crate::CoreError::InvalidRequest(
                "northbound daily source_at must start with YYYY-MM-DD".into(),
            )
        })?;
        if !matches!(source_at.as_bytes().get(10), None | Some(b' ') | Some(b'T')) {
            return Err(crate::CoreError::InvalidRequest(
                "northbound daily source_at date must end or be followed by a time separator"
                    .into(),
            ));
        }
        let source_date = IsoDate::new(source_date_text)?;
        if source_date != trading_date {
            return Err(crate::CoreError::InvalidRequest(format!(
                "northbound daily source date {} does not match trading date {}",
                source_date.as_str(),
                trading_date.as_str()
            )));
        }
        Ok(Self {
            trading_date,
            channel,
            total_turnover,
            total_trade_count,
            quota_balance,
            etf_turnover,
            top_turnover,
            evidence,
        })
    }

    pub fn trading_date(&self) -> &IsoDate {
        &self.trading_date
    }

    pub fn channel(&self) -> NorthboundChannel {
        self.channel
    }

    pub fn total_turnover(&self) -> Money {
        self.total_turnover
    }

    pub fn total_trade_count(&self) -> Quantity {
        self.total_trade_count
    }

    pub fn quota_balance(&self) -> NorthboundQuotaBalance {
        self.quota_balance
    }

    pub fn etf_turnover(&self) -> Money {
        self.etf_turnover
    }

    pub fn top_turnover(&self) -> &[NorthboundTopTurnover] {
        &self.top_turnover
    }

    pub fn evidence(&self) -> &SourceEvidence {
        &self.evidence
    }
}

#[derive(Deserialize)]
struct NorthboundDailyStatWire {
    trading_date: IsoDate,
    channel: NorthboundChannel,
    total_turnover: Money,
    total_trade_count: Quantity,
    quota_balance: NorthboundQuotaBalance,
    etf_turnover: Money,
    top_turnover: Vec<NorthboundTopTurnover>,
    evidence: SourceEvidence,
}

impl<'de> Deserialize<'de> for NorthboundDailyStat {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = NorthboundDailyStatWire::deserialize(deserializer)?;
        Self::new(
            wire.trading_date,
            wire.channel,
            wire.total_turnover,
            wire.total_trade_count,
            wire.quota_balance,
            wire.etf_turnover,
            wire.top_turnover,
            wire.evidence,
        )
        .map_err(de::Error::custom)
    }
}

/// One source-ranked post-close main-fund-flow record.
///
/// Board and price-limit metadata remain optional because they must come from a
/// source record rather than code-based inference.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PostCloseFlow {
    instrument: InstrumentId,
    name: Option<NonEmptyText>,
    trading_date: IsoDate,
    rank: PositiveU32,
    close: Price,
    change: Ratio,
    main_net: Money,
    main_net_ratio: Ratio,
    board: Option<crate::Board>,
    price_limit_rule: Option<crate::PriceLimitRule>,
    evidence: SourceEvidence,
}

impl PostCloseFlow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        instrument: InstrumentId,
        name: Option<NonEmptyText>,
        trading_date: IsoDate,
        rank: PositiveU32,
        close: Price,
        change: Ratio,
        main_net: Money,
        main_net_ratio: Ratio,
        board: Option<crate::Board>,
        price_limit_rule: Option<crate::PriceLimitRule>,
        evidence: SourceEvidence,
    ) -> Result<Self, crate::CoreError> {
        let source_at = evidence.source_at().ok_or_else(|| {
            crate::CoreError::InvalidRequest(
                "post-close flow evidence must include source_at".into(),
            )
        })?;
        let source_date_text = source_at.get(..10).ok_or_else(|| {
            crate::CoreError::InvalidRequest(
                "post-close flow source_at must start with YYYY-MM-DD".into(),
            )
        })?;
        if !matches!(source_at.as_bytes().get(10), None | Some(b' ') | Some(b'T')) {
            return Err(crate::CoreError::InvalidRequest(
                "post-close flow source_at date must end or be followed by a time separator".into(),
            ));
        }
        let source_date = IsoDate::new(source_date_text)?;
        if source_date != trading_date {
            return Err(crate::CoreError::InvalidRequest(format!(
                "post-close flow source date {} does not match trading date {}",
                source_date.as_str(),
                trading_date.as_str()
            )));
        }
        validate_post_close_observation(evidence.observed_at(), &trading_date)?;
        Ok(Self {
            instrument,
            name,
            trading_date,
            rank,
            close,
            change,
            main_net,
            main_net_ratio,
            board,
            price_limit_rule,
            evidence,
        })
    }

    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    pub fn name(&self) -> Option<&NonEmptyText> {
        self.name.as_ref()
    }

    pub fn trading_date(&self) -> &IsoDate {
        &self.trading_date
    }

    pub fn rank(&self) -> PositiveU32 {
        self.rank
    }

    pub fn close(&self) -> Price {
        self.close
    }

    pub fn change(&self) -> Ratio {
        self.change
    }

    pub fn main_net(&self) -> Money {
        self.main_net
    }

    pub fn main_net_ratio(&self) -> Ratio {
        self.main_net_ratio
    }

    pub fn board(&self) -> Option<crate::Board> {
        self.board
    }

    pub fn price_limit_rule(&self) -> Option<&crate::PriceLimitRule> {
        self.price_limit_rule.as_ref()
    }

    pub fn evidence(&self) -> &SourceEvidence {
        &self.evidence
    }
}

#[derive(Deserialize)]
struct PostCloseFlowWire {
    instrument: InstrumentId,
    name: Option<NonEmptyText>,
    trading_date: IsoDate,
    rank: PositiveU32,
    close: Price,
    change: Ratio,
    main_net: Money,
    main_net_ratio: Ratio,
    board: Option<crate::Board>,
    price_limit_rule: Option<crate::PriceLimitRule>,
    evidence: SourceEvidence,
}

impl<'de> Deserialize<'de> for PostCloseFlow {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = PostCloseFlowWire::deserialize(deserializer)?;
        Self::new(
            wire.instrument,
            wire.name,
            wire.trading_date,
            wire.rank,
            wire.close,
            wire.change,
            wire.main_net,
            wire.main_net_ratio,
            wire.board,
            wire.price_limit_rule,
            wire.evidence,
        )
        .map_err(de::Error::custom)
    }
}

fn validate_post_close_observation(
    observed_at: &str,
    trading_date: &IsoDate,
) -> Result<(), crate::CoreError> {
    let expected_prefix = format!("{}T", trading_date.as_str());
    let time = observed_at
        .strip_prefix(&expected_prefix)
        .and_then(|value| value.strip_suffix("+08:00"))
        .ok_or_else(|| {
            crate::CoreError::InvalidRequest(
                "post-close flow observed_at must use the trading date and +08:00".into(),
            )
        })?;
    let time = crate::ClockTime::parse(time)?;
    if time < crate::ClockTime::parse("15:35:00")? {
        return Err(crate::CoreError::InvalidRequest(
            "post-close flow cannot be captured before 15:35:00 Asia/Shanghai".into(),
        ));
    }
    Ok(())
}

macro_rules! impl_sourced {
    ($($record:ty),+ $(,)?) => {
        $(
            impl SourcedRecord for $record {
                fn provider_id(&self) -> crate::ProviderId {
                    self.evidence.provider()
                }

                fn evidence_batch_id(&self) -> &str {
                    self.evidence.batch_id()
                }
            }
        )+
    };
}

impl_sourced!(
    FundFlowPoint,
    BoardFlow,
    MarginBalance,
    BlockTrade,
    HolderCount,
    LockupEvent,
    DividendPlan,
    NorthboundDailyStat,
    PostCloseFlow,
);

/// Reusable bounded date-range request for one instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstrumentDateRangeRequest {
    instrument: InstrumentId,
    start: Option<IsoDate>,
    end: Option<IsoDate>,
    limit: PositiveU32,
}

impl InstrumentDateRangeRequest {
    pub fn new(instrument: InstrumentId, limit: PositiveU32) -> Result<Self, crate::CoreError> {
        if limit.get() > 10_000 {
            return Err(crate::CoreError::InvalidRequest(
                "date-range limit must be at most 10000".into(),
            ));
        }
        Ok(Self {
            instrument,
            start: None,
            end: None,
            limit,
        })
    }

    pub fn with_range(mut self, start: IsoDate, end: IsoDate) -> Result<Self, crate::CoreError> {
        if start > end {
            return Err(crate::CoreError::InvalidRequest(
                "date-range start must not exceed end".into(),
            ));
        }
        self.start = Some(start);
        self.end = Some(end);
        Ok(self)
    }

    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    pub fn start(&self) -> Option<&IsoDate> {
        self.start.as_ref()
    }

    pub fn end(&self) -> Option<&IsoDate> {
        self.end.as_ref()
    }

    pub fn limit(&self) -> PositiveU32 {
        self.limit
    }
}

#[derive(Deserialize)]
struct InstrumentDateRangeRequestWire {
    instrument: InstrumentId,
    start: Option<IsoDate>,
    end: Option<IsoDate>,
    limit: PositiveU32,
}

impl<'de> Deserialize<'de> for InstrumentDateRangeRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = InstrumentDateRangeRequestWire::deserialize(deserializer)?;
        let mut request = Self::new(wire.instrument, wire.limit).map_err(de::Error::custom)?;
        match (wire.start, wire.end) {
            (Some(start), Some(end)) => {
                request = request.with_range(start, end).map_err(de::Error::custom)?;
            }
            (None, None) => {}
            _ => return Err(de::Error::custom("date range requires both start and end")),
        }
        Ok(request)
    }
}

/// Request for an instrument or board fund-flow series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FundFlowRequest {
    scope: FlowScope,
    interval: FlowInterval,
    limit: PositiveU32,
}

impl FundFlowRequest {
    pub fn new(
        scope: FlowScope,
        interval: FlowInterval,
        limit: PositiveU32,
    ) -> Result<Self, crate::CoreError> {
        if limit.get() > 10_000 {
            return Err(crate::CoreError::InvalidRequest(
                "fund-flow limit must be at most 10000".into(),
            ));
        }
        Ok(Self {
            scope,
            interval,
            limit,
        })
    }

    pub fn scope(&self) -> &FlowScope {
        &self.scope
    }

    pub fn interval(&self) -> FlowInterval {
        self.interval
    }

    pub fn limit(&self) -> PositiveU32 {
        self.limit
    }
}

#[derive(Deserialize)]
struct FundFlowRequestWire {
    scope: FlowScope,
    interval: FlowInterval,
    limit: PositiveU32,
}

impl<'de> Deserialize<'de> for FundFlowRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = FundFlowRequestWire::deserialize(deserializer)?;
        Self::new(wire.scope, wire.interval, wire.limit).map_err(de::Error::custom)
    }
}

/// Bounded request for a source-ranked post-close flow snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostCloseFlowRequest {
    trading_date: IsoDate,
    limit: PositiveU32,
}

impl PostCloseFlowRequest {
    pub fn new(trading_date: IsoDate, limit: PositiveU32) -> Result<Self, crate::CoreError> {
        if limit.get() > 100 {
            return Err(crate::CoreError::InvalidRequest(
                "post-close flow limit must be at most 100".into(),
            ));
        }
        Ok(Self {
            trading_date,
            limit,
        })
    }

    pub fn trading_date(&self) -> &IsoDate {
        &self.trading_date
    }

    pub fn limit(&self) -> PositiveU32 {
        self.limit
    }
}

/// Request for one official northbound daily-statistics channel and date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NorthboundDailyRequest {
    trading_date: IsoDate,
    channel: NorthboundChannel,
}

impl NorthboundDailyRequest {
    pub fn new(trading_date: IsoDate, channel: NorthboundChannel) -> Self {
        Self {
            trading_date,
            channel,
        }
    }

    pub fn trading_date(&self) -> &IsoDate {
        &self.trading_date
    }

    pub fn channel(&self) -> NorthboundChannel {
        self.channel
    }
}

#[derive(Deserialize)]
struct PostCloseFlowRequestWire {
    trading_date: IsoDate,
    limit: PositiveU32,
}

impl<'de> Deserialize<'de> for PostCloseFlowRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = PostCloseFlowRequestWire::deserialize(deserializer)?;
        Self::new(wire.trading_date, wire.limit).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CapitalCapabilities {
    pub fund_flow_series: bool,
    pub board_flow: bool,
    pub margin: bool,
    pub block_trades: bool,
    pub holder_count: bool,
    pub lockups: bool,
    pub dividends: bool,
    #[serde(default)]
    pub post_close_flow: bool,
    #[serde(default)]
    pub northbound_daily_statistics: bool,
}

pub trait FundFlowSeries {
    type Error: std::error::Error + Send + Sync + 'static;
    fn fund_flow_series(
        &self,
        request: &FundFlowRequest,
    ) -> Result<DataBatch<FundFlowPoint>, Self::Error>;
}

pub trait BoardFlows {
    type Error: std::error::Error + Send + Sync + 'static;
    fn board_flows(
        &self,
        category: BoardCategory,
        interval: FlowInterval,
        limit: PositiveU32,
    ) -> Result<DataBatch<BoardFlow>, Self::Error>;
}

pub trait MarginData {
    type Error: std::error::Error + Send + Sync + 'static;
    fn margin_data(
        &self,
        request: &InstrumentDateRangeRequest,
    ) -> Result<DataBatch<MarginBalance>, Self::Error>;
}

pub trait BlockTrades {
    type Error: std::error::Error + Send + Sync + 'static;
    fn block_trades(
        &self,
        request: &InstrumentDateRangeRequest,
    ) -> Result<DataBatch<BlockTrade>, Self::Error>;
}

pub trait HolderCounts {
    type Error: std::error::Error + Send + Sync + 'static;
    fn holder_counts(
        &self,
        request: &InstrumentDateRangeRequest,
    ) -> Result<DataBatch<HolderCount>, Self::Error>;
}

pub trait InstitutionalHoldings {
    type Error: std::error::Error + Send + Sync + 'static;
    fn institutional_holdings(
        &self,
        request: &InstitutionalHoldingsRequest,
    ) -> Result<DataBatch<InstitutionalHolding>, Self::Error>;
}

pub trait LockupEvents {
    type Error: std::error::Error + Send + Sync + 'static;
    fn lockup_events(
        &self,
        request: &InstrumentDateRangeRequest,
    ) -> Result<DataBatch<LockupEvent>, Self::Error>;
}

pub trait DividendPlans {
    type Error: std::error::Error + Send + Sync + 'static;
    fn dividend_plans(
        &self,
        request: &InstrumentDateRangeRequest,
    ) -> Result<DataBatch<DividendPlan>, Self::Error>;
}

pub trait PostCloseFlows {
    type Error: std::error::Error + Send + Sync + 'static;
    fn post_close_flows(
        &self,
        request: &PostCloseFlowRequest,
    ) -> Result<DataBatch<PostCloseFlow>, Self::Error>;
}

pub trait NorthboundDailyStatistics {
    type Error: std::error::Error + Send + Sync + 'static;
    fn northbound_daily_statistics(
        &self,
        request: &NorthboundDailyRequest,
    ) -> Result<DataBatch<NorthboundDailyStat>, Self::Error>;
}

#[cfg(test)]
mod institutional_holding_tests {
    use super::*;
    use crate::{AssetClass, Exchange, ProviderId};

    fn instrument() -> InstrumentId {
        InstrumentId::new(Exchange::Shanghai, "600000", AssetClass::Equity).expect("instrument")
    }

    fn evidence() -> SourceEvidence {
        SourceEvidence::new(
            ProviderId::Eastmoney,
            "2026-12-07T08:00:00+08:00",
            "batch-1",
        )
        .expect("evidence")
        .with_source_at("2026-10-31T00:00:00+08:00")
        .expect("source_at")
    }

    #[test]
    fn report_date_must_be_a_quarter_end() {
        let date = IsoDate::new("2026-09-29").expect("date");
        let error = InstitutionalHoldingsRequest::new(date, vec![InstitutionalHolderType::Social])
            .expect_err("non-quarter date must fail");
        assert!(error.to_string().contains("quarter end"));
    }

    #[test]
    fn holder_types_must_be_non_empty_and_unique() {
        let date = IsoDate::new("2026-09-30").expect("date");
        assert!(InstitutionalHoldingsRequest::new(date.clone(), Vec::new()).is_err());
        assert!(InstitutionalHoldingsRequest::new(
            date,
            vec![
                InstitutionalHolderType::Social,
                InstitutionalHolderType::Social
            ]
        )
        .is_err());
    }

    #[test]
    fn holding_rejects_rank_above_ten_and_bad_hash() {
        let record = || {
            InstitutionalHolding::new(
                IsoDate::new("2026-09-30").expect("date"),
                instrument(),
                NonEmptyText::new("全国社保基金一零四组合").expect("name"),
                InstitutionalHolderType::Social,
                PositiveU32::new(11).expect("rank"),
                Quantity::new(100.0).expect("shares"),
                None,
                IsoDate::new("2026-10-30").expect("notice"),
                NonEmptyText::new("revision").expect("revision"),
                NonEmptyText::new("https://example.test/query").expect("url"),
                NonEmptyText::new("a".repeat(64)).expect("hash"),
                evidence(),
            )
        };
        assert!(record().is_err());

        let short_hash = InstitutionalHolding::new(
            IsoDate::new("2026-09-30").expect("date"),
            instrument(),
            NonEmptyText::new("全国社保基金一零四组合").expect("name"),
            InstitutionalHolderType::Social,
            PositiveU32::new(1).expect("rank"),
            Quantity::new(100.0).expect("shares"),
            None,
            IsoDate::new("2026-10-30").expect("notice"),
            NonEmptyText::new("revision").expect("revision"),
            NonEmptyText::new("https://example.test/query").expect("url"),
            NonEmptyText::new("abc").expect("hash"),
            evidence(),
        );
        assert!(short_hash.is_err());
    }

    #[test]
    fn holding_carries_holder_type_rule_version() {
        let holding = InstitutionalHolding::new(
            IsoDate::new("2026-09-30").expect("date"),
            instrument(),
            NonEmptyText::new("全国社保基金一零四组合").expect("name"),
            InstitutionalHolderType::Social,
            PositiveU32::new(1).expect("rank"),
            Quantity::new(100.0).expect("shares"),
            None,
            IsoDate::new("2026-10-30").expect("notice"),
            NonEmptyText::new("revision").expect("revision"),
            NonEmptyText::new("https://example.test/query").expect("url"),
            NonEmptyText::new("a".repeat(64)).expect("hash"),
            evidence(),
        )
        .expect("holding");
        assert_eq!(
            holding.holder_type_rule_version().as_str(),
            INSTITUTIONAL_HOLDER_TYPE_RULE_VERSION
        );
    }
}

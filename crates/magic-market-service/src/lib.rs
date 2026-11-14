#![forbid(unsafe_code)]
//! Transport-neutral external query facade.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
};

use thiserror::Error;

macro_rules! define_operations {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub enum Operation {
            $($variant),+
        }

        pub const ALL_OPERATIONS: &[Operation] = &[
            $(Operation::$variant),+
        ];

        impl Operation {
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }
        }
    };
}

define_operations! {
    HistoricalBars => "historical_bars",
    MinuteData => "minute_data",
    RealtimeQuotes => "realtime_quotes",
    MoneyFlows => "money_flows",
    OrderBooks => "order_books",
    Auctions => "auctions",
    Trades => "trades",
    SecurityMetadata => "security_metadata",
    GlobalIndices => "global_indices",
    ForeignExchange => "foreign_exchange",
    EconomicCalendar => "economic_calendar",
    FuturesDelivery => "futures_delivery",
    ReferenceRates => "reference_rates",
    OfficialFxFixings => "official_fx_fixings",
    EconomicSeries => "economic_series",
    CompanyFilings => "company_filings",
    GlobalNews => "global_news",
    Announcements => "announcements",
    MarketAnnouncements => "market_announcements",
    InvestorQuestions => "investor_questions",
    PolicyDocuments => "policy_documents",
    SecurityProfiles => "security_profiles",
    FinancialStatements => "financial_statements",
    MarketStatistics => "market_statistics",
    TechnicalBars => "technical_bars",
    CorporateActions => "corporate_actions",
    BoardDirectory => "board_directory",
    BoardConstituents => "board_constituents",
    BoardMemberships => "board_memberships",
    ResearchReports => "research_reports",
    ResearchDocuments => "research_documents",
    Consensus => "consensus",
    TargetPrices => "target_prices",
    SemanticSearch => "semantic_search",
    FundFlowSeries => "fund_flow_series",
    BoardFlows => "board_flows",
    MarginData => "margin_data",
    BlockTrades => "block_trades",
    HolderCounts => "holder_counts",
    LockupEvents => "lockup_events",
    DividendPlans => "dividend_plans",
    PostCloseFlows => "post_close_flows",
    NorthboundDaily => "northbound_daily",
    LimitPools => "limit_pools",
    StrongStockReasons => "strong_stock_reasons",
    DragonTiger => "dragon_tiger",
    MarketDragonTiger => "market_dragon_tiger",
    DragonTigerDiscovery => "dragon_tiger_discovery",
    MarketRankings => "market_rankings",
    MarketBreadth => "market_breadth",
    Popularity => "popularity",
    ConceptHits => "concept_hits",
    OptionData => "option_data",
    ProviderTopNRankings => "provider_top_n_rankings",
    InstrumentNews => "instrument_news",
    IndexQuotes => "index_quotes",
    IntradayShape => "intraday_shape",
    T0Evidence => "t0_evidence",
    OutcomeDailyBars => "outcome_daily_bars",
    UpperLimitPoolReview => "upper_limit_pool_review",
    CurrentAuctionObservations => "current_auction_observations",
    EconomicReleaseObservations => "economic_release_observations",
    EconomicReleaseSchedule => "economic_release_schedule",
    OfficialPublications => "official_publications",
    OfficialPublication => "official_publication",
    TradingCalendar => "trading_calendar",
    QualifiedTradingFacts => "qualified_trading_facts",
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalPayload {
    schema: String,
    schema_version: u32,
    data: Vec<u8>,
}

impl CanonicalPayload {
    pub fn new(
        schema: impl Into<String>,
        schema_version: u32,
        data: Vec<u8>,
        maximum_bytes: usize,
    ) -> Result<Self, ServiceError> {
        let schema = schema.into();
        if schema.trim().is_empty() {
            return Err(ServiceError::InvalidRequest(
                "payload schema is required".to_owned(),
            ));
        }
        if schema_version == 0 {
            return Err(ServiceError::InvalidRequest(
                "payload schema version must be positive".to_owned(),
            ));
        }
        if data.is_empty() {
            return Err(ServiceError::InvalidRequest(
                "payload data is required".to_owned(),
            ));
        }
        if maximum_bytes == 0 || data.len() > maximum_bytes {
            return Err(ServiceError::ResourceExhausted(format!(
                "payload size {} exceeds maximum {maximum_bytes}",
                data.len()
            )));
        }
        serde_json::from_slice::<serde_json::Value>(&data).map_err(|error| {
            ServiceError::InvalidRequest(format!("payload is not valid JSON: {error}"))
        })?;
        Ok(Self {
            schema,
            schema_version,
            data,
        })
    }

    #[must_use]
    pub fn schema(&self) -> &str {
        &self.schema
    }

    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Consumes the payload as `(schema, schema_version, data)` without copying.
    #[must_use]
    pub fn into_parts(self) -> (String, u32, Vec<u8>) {
        (self.schema, self.schema_version, self.data)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryCommand {
    request_id: String,
    operation: Operation,
    preferred_provider: Option<String>,
    payload: CanonicalPayload,
    allow_unadmitted: bool,
}

impl QueryCommand {
    pub fn new(
        request_id: impl Into<String>,
        operation: Operation,
        preferred_provider: Option<String>,
        payload: CanonicalPayload,
    ) -> Result<Self, ServiceError> {
        let request_id = request_id.into();
        if request_id.trim().is_empty() {
            return Err(ServiceError::InvalidRequest(
                "request_id is required".to_owned(),
            ));
        }
        let preferred_provider = preferred_provider
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        Ok(Self {
            request_id,
            operation,
            preferred_provider,
            payload,
            allow_unadmitted: false,
        })
    }

    #[must_use]
    pub const fn with_unadmitted_access(mut self, allow_unadmitted: bool) -> Self {
        self.allow_unadmitted = allow_unadmitted;
        self
    }

    #[must_use]
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    #[must_use]
    pub const fn operation(&self) -> Operation {
        self.operation
    }

    #[must_use]
    pub fn preferred_provider(&self) -> Option<&str> {
        self.preferred_provider.as_deref()
    }

    #[must_use]
    pub const fn payload(&self) -> &CanonicalPayload {
        &self.payload
    }

    #[must_use]
    pub const fn allows_unadmitted(&self) -> bool {
        self.allow_unadmitted
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryResult {
    pub provider: String,
    pub batch_id: String,
    pub complete: bool,
    pub observed_at: String,
    pub source_at: Option<String>,
    pub records: Vec<CanonicalPayload>,
    pub repository_admitted: bool,
    pub diagnostic_blocker: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capability {
    pub operation: Operation,
    pub repository_admitted: bool,
    pub runtime_available: bool,
    pub provider: String,
    pub exact_scope: String,
    pub blocker: Option<String>,
    pub diagnostic_available: bool,
}

type Handler = Arc<dyn Fn(QueryCommand) -> Result<QueryResult, ServiceError> + Send + Sync>;

#[derive(Clone)]
struct Registration {
    capability: Capability,
    handler: Option<Handler>,
    realtime_quote_in_flight: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct OperationRegistry {
    registrations: BTreeMap<Operation, Vec<Registration>>,
    default_providers: BTreeMap<Operation, String>,
}

impl OperationRegistry {
    #[must_use]
    pub fn all_unadmitted(blocker: impl Into<String>) -> Self {
        let blocker = blocker.into();
        let registrations = ALL_OPERATIONS
            .iter()
            .copied()
            .map(|operation| {
                (
                    operation,
                    vec![Registration {
                        capability: Capability {
                            operation,
                            repository_admitted: false,
                            runtime_available: false,
                            provider: String::new(),
                            exact_scope: String::new(),
                            blocker: Some(blocker.clone()),
                            diagnostic_available: false,
                        },
                        handler: None,
                        realtime_quote_in_flight: Arc::new(AtomicBool::new(false)),
                    }],
                )
            })
            .collect();
        Self {
            registrations,
            default_providers: BTreeMap::new(),
        }
    }

    /// Select an admitted default without making registration order part of the contract.
    pub fn set_default_provider(
        &mut self,
        operation: Operation,
        provider: &str,
    ) -> Result<(), ServiceError> {
        if matches!(operation, Operation::LimitPools | Operation::RealtimeQuotes) {
            return Err(ServiceError::InvalidRequest(
                "routed operations do not accept a single default provider".to_owned(),
            ));
        }
        let registered = self
            .registrations
            .get(&operation)
            .is_some_and(|registrations| {
                registrations.iter().any(|registration| {
                    registration.capability.provider == provider
                        && registration.capability.repository_admitted
                        && registration.capability.runtime_available
                        && registration.handler.is_some()
                })
            });
        if !registered {
            return Err(ServiceError::InvalidRequest(format!(
                "default provider {provider} is not an admitted, available handler for {operation:?}"
            )));
        }
        self.default_providers
            .insert(operation, provider.to_owned());
        Ok(())
    }

    #[must_use]
    pub fn default_provider(&self, operation: Operation) -> Option<&str> {
        self.default_providers.get(&operation).map(String::as_str)
    }

    pub fn register_unavailable(&mut self, capability: Capability) -> Result<(), ServiceError> {
        validate_capability(&capability, false)?;
        self.insert_registration(Registration {
            capability,
            handler: None,
            realtime_quote_in_flight: Arc::new(AtomicBool::new(false)),
        });
        Ok(())
    }

    pub fn register_diagnostic_handler<F>(
        &mut self,
        mut capability: Capability,
        handler: F,
    ) -> Result<(), ServiceError>
    where
        F: Fn(QueryCommand) -> Result<QueryResult, ServiceError> + Send + Sync + 'static,
    {
        capability.diagnostic_available = true;
        validate_diagnostic_capability(&capability)?;
        self.insert_registration(Registration {
            capability,
            handler: Some(Arc::new(handler)),
            realtime_quote_in_flight: Arc::new(AtomicBool::new(false)),
        });
        Ok(())
    }

    pub fn register_handler<F>(
        &mut self,
        capability: Capability,
        handler: F,
    ) -> Result<(), ServiceError>
    where
        F: Fn(QueryCommand) -> Result<QueryResult, ServiceError> + Send + Sync + 'static,
    {
        validate_capability(&capability, true)?;
        self.insert_registration(Registration {
            capability,
            handler: Some(Arc::new(handler)),
            realtime_quote_in_flight: Arc::new(AtomicBool::new(false)),
        });
        Ok(())
    }

    fn insert_registration(&mut self, registration: Registration) {
        let operation = registration.capability.operation;
        let provider = registration.capability.provider.clone();
        let registrations = self.registrations.entry(operation).or_default();
        registrations.retain(|existing| {
            !existing.capability.provider.is_empty() && existing.capability.provider != provider
        });
        registrations.push(registration);
    }

    #[must_use]
    pub fn capabilities(&self) -> Vec<Capability> {
        self.registrations
            .values()
            .flatten()
            .map(|registration| registration.capability.clone())
            .collect()
    }

    pub fn execute(&self, command: QueryCommand) -> Result<QueryResult, ServiceError> {
        let registrations = self
            .registrations
            .get(&command.operation)
            .ok_or_else(|| ServiceError::Internal("operation registry is incomplete".to_owned()))?;
        if command.preferred_provider().is_none() && command.operation == Operation::LimitPools {
            return Self::execute_limit_pool_route(registrations, command);
        }
        if command.preferred_provider().is_none() && command.operation == Operation::RealtimeQuotes
        {
            return Self::execute_realtime_quote_race(registrations, command);
        }
        let registration = if let Some(preferred) = command.preferred_provider() {
            registrations
                .iter()
                .find(|registration| registration.capability.provider == preferred)
                .ok_or_else(|| ServiceError::Unsupported {
                    operation: command.operation,
                    reason: format!("provider {preferred} is not registered for this operation"),
                })?
        } else {
            let eligible = |registration: &&Registration| {
                registration.capability.repository_admitted
                    && registration.capability.runtime_available
                    && registration.handler.is_some()
            };
            self.default_providers
                .get(&command.operation)
                .and_then(|provider| {
                    registrations.iter().find(|registration| {
                        registration.capability.provider == *provider && eligible(registration)
                    })
                })
                .or_else(|| registrations.iter().find(eligible))
                .or_else(|| registrations.first())
                .ok_or_else(|| {
                    ServiceError::Internal("operation has no registrations".to_owned())
                })?
        };
        Self::execute_registration(registration, command)
    }

    fn execute_realtime_quote_race(
        registrations: &[Registration],
        command: QueryCommand,
    ) -> Result<QueryResult, ServiceError> {
        let candidates = registrations
            .iter()
            .filter(|registration| {
                registration.capability.repository_admitted
                    && registration.capability.runtime_available
                    && registration.handler.is_some()
            })
            .cloned()
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return registrations
                .first()
                .ok_or_else(|| ServiceError::Internal("operation has no registrations".to_owned()))
                .and_then(|registration| Self::execute_registration(registration, command));
        }

        let (sender, receiver) = mpsc::channel();
        let candidate_count = candidates.len();
        let mut attempts = vec![None; candidates.len()];
        let mut no_price_lists: Vec<Option<Vec<String>>> = vec![None; candidate_count];
        let mut first_invalid_request = None;
        let mut invalid_request_count = 0_usize;
        let mut running = 0_usize;
        for (index, registration) in candidates.into_iter().enumerate() {
            let provider = registration.capability.provider.clone();
            if registration
                .realtime_quote_in_flight
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                attempts[index] = Some(ProviderAttempt::new(
                    provider,
                    "failed",
                    "provider_busy",
                    true,
                    false,
                )?);
                continue;
            }

            let worker_sender = sender.clone();
            let worker_command = command.clone();
            let in_flight = registration.realtime_quote_in_flight.clone();
            let spawn_failure_gate = in_flight.clone();
            let spawn_failure_provider = provider.clone();
            let spawn = thread::Builder::new()
                .name(format!("quote-race-{provider}"))
                .spawn(move || {
                    let permit = RealtimeQuotePermit(in_flight);
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        Self::execute_registration(&registration, worker_command)
                    }))
                    .unwrap_or_else(|_| {
                        Err(ServiceError::Internal(
                            "realtime quote provider worker panicked".to_owned(),
                        ))
                    });
                    // Release before send so a request that observes this result never sees the provider as busy.
                    drop(permit);
                    let _ = worker_sender.send((index, provider, result));
                });
            if spawn.is_err() {
                spawn_failure_gate.store(false, Ordering::Release);
                attempts[index] = Some(ProviderAttempt::new(
                    spawn_failure_provider,
                    "failed",
                    "worker_unavailable",
                    true,
                    false,
                )?);
                continue;
            }
            running += 1;
        }
        drop(sender);

        for _ in 0..running {
            let (index, provider, result) = receiver.recv().map_err(|_| {
                ServiceError::Internal("realtime quote race channel closed".to_owned())
            })?;
            match result {
                Ok(result) if !result.records.is_empty() => return Ok(result),
                Ok(_) => {
                    attempts[index] = Some(ProviderAttempt::new(
                        provider,
                        "rejected",
                        "response_invalid",
                        false,
                        false,
                    )?);
                }
                Err(error @ ServiceError::InvalidRequest(_)) => {
                    invalid_request_count += 1;
                    attempts[index] = Some(provider_attempt_from_error(&provider, &error)?);
                    if first_invalid_request.is_none() {
                        first_invalid_request = Some(error);
                    }
                }
                Err(error) => {
                    if let ServiceError::ProviderFailure {
                        kind: ProviderFailureKind::NoLastTradedPrice,
                        instruments,
                        ..
                    } = &error
                    {
                        no_price_lists[index] = Some(instruments.clone());
                    }
                    attempts[index] = Some(provider_attempt_from_error(&provider, &error)?);
                }
            }
        }

        if invalid_request_count == attempts.len() {
            return Err(first_invalid_request.expect("every quote provider rejected the request"));
        }

        // Top-level attribution is the final failing arm in route order; lists
        // are never merged and the first arm's list is never used, because the
        // arms can disagree about which instruments have no last price.
        let instruments = no_price_lists
            .into_iter()
            .rev()
            .flatten()
            .next()
            .unwrap_or_default();
        Err(ServiceError::ProviderRouteFailure {
            operation: Operation::RealtimeQuotes,
            exhausted: true,
            attempts: attempts.into_iter().flatten().collect(),
            instruments,
        })
    }

    fn execute_limit_pool_route(
        registrations: &[Registration],
        command: QueryCommand,
    ) -> Result<QueryResult, ServiceError> {
        let candidates = registrations.iter().filter(|registration| {
            registration.capability.repository_admitted
                && registration.capability.runtime_available
                && registration.handler.is_some()
        });
        let mut attempts = Vec::new();
        let mut declined_count = 0_usize;
        let mut first_scope_decline = None;
        for registration in candidates {
            match Self::execute_registration(registration, command.clone()) {
                Ok(result) if result.complete => return Ok(result),
                Ok(_) => {
                    // A truncated batch is a sanctioned quality state rather than
                    // a fault, so this candidate cannot prove the pool is whole
                    // and the route keeps looking for one that can.
                    attempts.push(ProviderAttempt::new(
                        &registration.capability.provider,
                        "rejected",
                        "response_invalid",
                        false,
                        false,
                    )?);
                }
                Err(error) => {
                    let attempt =
                        provider_attempt_from_error(&registration.capability.provider, &error)?;
                    let retryable = attempt.retryable();
                    // A candidate that does not serve this exact scope is not
                    // speaking for the operation; the candidates that do can
                    // still answer, so it must not deny the caller their batch.
                    let scope_declined = matches!(error, ServiceError::Unsupported { .. });
                    // A candidate that cannot attest this exact date is speaking
                    // for itself rather than for the request: its own source has
                    // not published the requested date, which says nothing about
                    // the candidates that have. It advances the route like a
                    // scope decline but is deliberately not counted as one,
                    // because a date no candidate could attest is an exhausted
                    // route and keeps the bounded attempt trace of every
                    // candidate it tried.
                    let source_precondition = matches!(error, ServiceError::FailedPrecondition(_));
                    if scope_declined {
                        declined_count += 1;
                        first_scope_decline.get_or_insert(error);
                    }
                    attempts.push(attempt);
                    if !retryable && !scope_declined && !source_precondition {
                        return Err(ServiceError::ProviderRouteFailure {
                            operation: Operation::LimitPools,
                            exhausted: false,
                            attempts,
                            instruments: Vec::new(),
                        });
                    }
                }
            }
        }
        // A scope no registered candidate serves stays a fail-closed
        // unsupported scope rather than a route that merely came up empty.
        if !attempts.is_empty() && declined_count == attempts.len() {
            return Err(first_scope_decline.expect("every candidate declined the scope"));
        }
        if attempts.is_empty() {
            return registrations
                .first()
                .ok_or_else(|| ServiceError::Internal("operation has no registrations".to_owned()))
                .and_then(|registration| Self::execute_registration(registration, command));
        }
        Err(ServiceError::ProviderRouteFailure {
            operation: Operation::LimitPools,
            exhausted: true,
            attempts,
            instruments: Vec::new(),
        })
    }

    fn execute_registration(
        registration: &Registration,
        command: QueryCommand,
    ) -> Result<QueryResult, ServiceError> {
        let capability = &registration.capability;
        if !capability.repository_admitted && !command.allows_unadmitted() {
            return Err(ServiceError::Unsupported {
                operation: command.operation,
                reason: capability
                    .blocker
                    .clone()
                    .unwrap_or_else(|| "repository capability is unadmitted".to_owned()),
            });
        }
        if !capability.repository_admitted && !capability.diagnostic_available {
            return Err(ServiceError::Unsupported {
                operation: command.operation,
                reason: capability.blocker.clone().unwrap_or_else(|| {
                    "repository capability has no diagnostic handler".to_owned()
                }),
            });
        }
        if capability.repository_admitted && !capability.runtime_available {
            return Err(ServiceError::Unavailable {
                operation: command.operation,
                reason: capability
                    .blocker
                    .clone()
                    .unwrap_or_else(|| "runtime capability is unavailable".to_owned()),
            });
        }
        let handler = registration.handler.as_ref().ok_or_else(|| {
            ServiceError::Internal("admitted runtime capability has no handler".to_owned())
        })?;
        let mut result = handler(command)?;
        result.repository_admitted = capability.repository_admitted;
        result.diagnostic_blocker = if capability.repository_admitted {
            None
        } else {
            capability.blocker.clone()
        };
        if !capability.repository_admitted {
            result.complete = false;
        }
        Ok(result)
    }
}

struct RealtimeQuotePermit(Arc<AtomicBool>);

impl Drop for RealtimeQuotePermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn provider_attempt_from_error(
    provider: &str,
    error: &ServiceError,
) -> Result<ProviderAttempt, ServiceError> {
    let (outcome, reason_code, retryable) = match error {
        ServiceError::ResourceExhausted(_) => ("failed", "rate_limited", true),
        ServiceError::DeadlineExceeded(_) => ("failed", "timeout", true),
        ServiceError::Unavailable { .. } => ("failed", "unavailable", true),
        ServiceError::ProviderFailure { kind, .. } => match kind {
            ProviderFailureKind::RateLimited => ("failed", "rate_limited", true),
            ProviderFailureKind::Unavailable => ("failed", "unavailable", true),
            ProviderFailureKind::AuthenticationRejected => {
                ("rejected", "authentication_rejected", false)
            }
            ProviderFailureKind::QueryRejected => ("rejected", "query_rejected", false),
            ProviderFailureKind::ResponseInvalid => ("rejected", "response_invalid", false),
            ProviderFailureKind::NoLastTradedPrice => ("rejected", "no_last_traded_price", false),
        },
        ServiceError::InvalidRequest(_) => ("rejected", "invalid_request", false),
        ServiceError::Unsupported { .. } => ("rejected", "unsupported", false),
        ServiceError::Unauthenticated => ("rejected", "unauthenticated", false),
        ServiceError::PermissionDenied(_) => ("rejected", "permission_denied", false),
        ServiceError::ProviderRouteFailure { exhausted, .. } => (
            "rejected",
            if *exhausted {
                "provider_route_exhausted"
            } else {
                "provider_route_stopped"
            },
            false,
        ),
        ServiceError::FailedPrecondition(_) => ("rejected", "source_precondition", false),
        ServiceError::InvalidEvidence { .. } => ("rejected", "invalid_evidence", false),
        ServiceError::Internal(_) => ("rejected", "internal", false),
    };
    ProviderAttempt::new(provider, outcome, reason_code, retryable, false)
}

fn validate_capability(
    capability: &Capability,
    requires_handler: bool,
) -> Result<(), ServiceError> {
    if capability.provider.trim().is_empty() && (capability.repository_admitted || requires_handler)
    {
        return Err(ServiceError::InvalidRequest(
            "admitted capability provider is required".to_owned(),
        ));
    }
    if capability.exact_scope.trim().is_empty()
        && (capability.repository_admitted || requires_handler)
    {
        return Err(ServiceError::InvalidRequest(
            "admitted capability exact scope is required".to_owned(),
        ));
    }
    if capability.runtime_available && !capability.repository_admitted {
        return Err(ServiceError::InvalidRequest(
            "runtime availability cannot promote repository admission".to_owned(),
        ));
    }
    if requires_handler && !(capability.repository_admitted && capability.runtime_available) {
        return Err(ServiceError::InvalidRequest(
            "handler requires admitted and runtime-available capability".to_owned(),
        ));
    }
    Ok(())
}

fn validate_diagnostic_capability(capability: &Capability) -> Result<(), ServiceError> {
    validate_capability(capability, false)?;
    if capability.repository_admitted || capability.runtime_available {
        return Err(ServiceError::InvalidRequest(
            "diagnostic handler must remain repository-unadmitted and runtime-unavailable"
                .to_owned(),
        ));
    }
    if capability.provider.trim().is_empty()
        || capability.exact_scope.trim().is_empty()
        || capability.blocker.as_deref().is_none_or(str::is_empty)
    {
        return Err(ServiceError::InvalidRequest(
            "diagnostic handler requires provider, exact scope and blocker".to_owned(),
        ));
    }
    Ok(())
}

pub trait BlockingQueryGateway: Send + Sync + 'static {
    fn capabilities(&self) -> Vec<Capability>;
    fn execute(&self, command: QueryCommand) -> Result<QueryResult, ServiceError>;
}

impl BlockingQueryGateway for OperationRegistry {
    fn capabilities(&self) -> Vec<Capability> {
        Self::capabilities(self)
    }

    fn execute(&self, command: QueryCommand) -> Result<QueryResult, ServiceError> {
        Self::execute(self, command)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderFailureKind {
    AuthenticationRejected,
    RateLimited,
    QueryRejected,
    ResponseInvalid,
    Unavailable,
    /// The source has no last-traded price for one or more requested
    /// instruments (call auction, suspension). Not a transport failure: the
    /// caller may retry without those instruments or use order books.
    NoLastTradedPrice,
}

/// One bounded, client-safe step in an ordered provider route failure.
///
/// Free-form upstream messages deliberately remain outside this type.  The
/// external boundary may persist these values without leaking credentials or
/// provider response text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderAttempt {
    provider: String,
    outcome: String,
    reason_code: String,
    retryable: bool,
    terminal: bool,
}

impl ProviderAttempt {
    pub fn new(
        provider: impl Into<String>,
        outcome: impl Into<String>,
        reason_code: impl Into<String>,
        retryable: bool,
        terminal: bool,
    ) -> Result<Self, ServiceError> {
        let provider = provider.into();
        let outcome = outcome.into();
        let reason_code = reason_code.into();
        if provider.trim() != provider
            || provider.is_empty()
            || provider.len() > 64
            || provider.chars().any(char::is_control)
        {
            return Err(ServiceError::Internal(
                "provider attempt identity is invalid".to_owned(),
            ));
        }
        if !matches!(outcome.as_str(), "failed" | "rejected" | "selected") {
            return Err(ServiceError::Internal(
                "provider attempt outcome is invalid".to_owned(),
            ));
        }
        if reason_code.is_empty()
            || reason_code.len() > 64
            || !reason_code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        {
            return Err(ServiceError::Internal(
                "provider attempt reason code is invalid".to_owned(),
            ));
        }
        if !provider_attempt_state_is_valid(&outcome, &reason_code, retryable, terminal) {
            return Err(ServiceError::Internal(
                "provider attempt state is outside the closed contract".to_owned(),
            ));
        }
        Ok(Self {
            provider,
            outcome,
            reason_code,
            retryable,
            terminal,
        })
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn outcome(&self) -> &str {
        &self.outcome
    }

    pub fn reason_code(&self) -> &str {
        &self.reason_code
    }

    pub const fn retryable(&self) -> bool {
        self.retryable
    }

    pub const fn terminal(&self) -> bool {
        self.terminal
    }
}

fn provider_attempt_state_is_valid(
    outcome: &str,
    reason_code: &str,
    retryable: bool,
    terminal: bool,
) -> bool {
    match outcome {
        "selected" => reason_code == "selected" && !retryable && !terminal,
        "rejected" => {
            !retryable
                && !terminal
                && matches!(
                    reason_code,
                    "authentication_rejected"
                        | "query_rejected"
                        | "response_invalid"
                        | "no_last_traded_price"
                        | "invalid_request"
                        | "unsupported"
                        | "unauthenticated"
                        | "permission_denied"
                        | "provider_route_exhausted"
                        | "provider_route_stopped"
                        | "source_precondition"
                        | "invalid_evidence"
                        | "internal"
                        | "transport"
                        | "timeout"
                        | "rate_limited"
                        | "no_data"
                        | "protocol"
                        | "quality"
                        | "evidence"
                        | "provider"
                )
        }
        "failed" => {
            let expected_retryable = match reason_code {
                "transport" | "timeout" | "rate_limited" | "unavailable" | "provider_busy"
                | "worker_unavailable" => Some(true),
                "invalid_request" | "unsupported" | "no_data" | "protocol" | "quality"
                | "evidence" | "provider" => Some(false),
                _ => None,
            };
            expected_retryable == Some(retryable)
        }
        _ => false,
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ServiceError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("operation {operation:?} is unsupported: {reason}")]
    Unsupported {
        operation: Operation,
        reason: String,
    },
    #[error("authentication failed")]
    Unauthenticated,
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("resource exhausted: {0}")]
    ResourceExhausted(String),
    #[error("deadline exceeded: {0}")]
    DeadlineExceeded(String),
    #[error("operation {operation:?} is unavailable: {reason}")]
    Unavailable {
        operation: Operation,
        reason: String,
    },
    #[error("{provider} provider failure for operation {operation:?}: {kind:?}")]
    ProviderFailure {
        operation: Operation,
        provider: String,
        kind: ProviderFailureKind,
        provider_reason: String,
        /// Codes reported by the failing arm for `no_last_traded_price`;
        /// empty for every other kind.
        instruments: Vec<String>,
    },
    #[error("provider route failed for operation {operation:?}")]
    ProviderRouteFailure {
        operation: Operation,
        exhausted: bool,
        attempts: Vec<ProviderAttempt>,
        /// Codes from the final failing arm when its kind was
        /// `no_last_traded_price`; never merged across arms.
        instruments: Vec<String>,
    },
    #[error("source precondition failed: {0}")]
    FailedPrecondition(String),
    #[error("invalid {provider} evidence ({evidence_code}, {evidence_field}): {message}")]
    InvalidEvidence {
        provider: String,
        evidence_code: String,
        evidence_field: String,
        record_index: Option<u32>,
        message: String,
    },
    #[error("internal service error: {0}")]
    Internal(String),
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Mutex,
        },
        thread,
        time::Duration,
    };

    use super::*;

    fn payload() -> CanonicalPayload {
        CanonicalPayload::new("test.request", 1, br#"{"value":1}"#.to_vec(), 1024).unwrap()
    }

    #[test]
    fn provider_attempt_contract_rejects_unknown_or_conflicting_states() {
        assert!(ProviderAttempt::new("Tencent", "failed", "transport", true, false).is_ok());
        assert!(ProviderAttempt::new("Tdx", "rejected", "evidence", false, false).is_ok());
        assert!(ProviderAttempt::new("Tdx", "selected", "selected", false, false).is_ok());

        assert!(ProviderAttempt::new("Tencent", "failed", "new_reason", true, false).is_err());
        assert!(ProviderAttempt::new("Tencent", "failed", "transport", false, false).is_err());
        assert!(ProviderAttempt::new("Tencent", "rejected", "evidence", true, false).is_err());
        assert!(ProviderAttempt::new("Tencent", "rejected", "evidence", false, true).is_err());
        assert!(ProviderAttempt::new("Tencent", "selected", "selected", true, false).is_err());
        assert!(ProviderAttempt::new("Tencent", "selected", "transport", false, false).is_err());
    }

    fn command(operation: Operation, provider: Option<&str>) -> QueryCommand {
        QueryCommand::new(
            "request-1",
            operation,
            provider.map(str::to_owned),
            payload(),
        )
        .unwrap()
    }

    #[test]
    fn registry_is_exhaustive_and_unadmitted_fails_before_handler() {
        let registry = OperationRegistry::all_unadmitted("evidence missing");
        assert_eq!(registry.capabilities().len(), ALL_OPERATIONS.len());
        assert!(matches!(
            registry.execute(command(Operation::RealtimeQuotes, None)),
            Err(ServiceError::Unsupported { .. })
        ));
    }

    #[test]
    fn admitted_handler_runs_and_provider_mismatch_does_not() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Tencent".to_owned(),
                    exact_scope: "A-share equity quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Tencent".to_owned(),
                        batch_id: "batch-1".to_owned(),
                        complete: true,
                        observed_at: "2026-08-13T00:00:00Z".to_owned(),
                        source_at: Some("2026-08-13T00:00:00Z".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        assert!(matches!(
            registry.execute(command(Operation::RealtimeQuotes, Some("Tdx"))),
            Err(ServiceError::Unsupported { .. })
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let result = registry
            .execute(command(Operation::RealtimeQuotes, Some("Tencent")))
            .unwrap();
        assert_eq!(result.provider, "Tencent");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn configured_default_news_provider_is_independent_of_registration_order() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Eastmoney", "WallstreetCn"] {
            let name = provider.to_owned();
            registry
                .register_handler(
                    Capability {
                        operation: Operation::GlobalNews,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: name.clone(),
                        exact_scope: "bounded news".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    move |_| {
                        Ok(QueryResult {
                            provider: name.clone(),
                            batch_id: "batch".to_owned(),
                            complete: true,
                            observed_at: "2026-09-25T00:00:00Z".to_owned(),
                            source_at: None,
                            records: vec![payload()],
                            repository_admitted: true,
                            diagnostic_blocker: None,
                        })
                    },
                )
                .unwrap();
        }
        registry
            .set_default_provider(Operation::GlobalNews, "WallstreetCn")
            .unwrap();
        assert_eq!(
            registry.default_provider(Operation::GlobalNews),
            Some("WallstreetCn")
        );
        assert!(registry
            .set_default_provider(Operation::GlobalNews, "missing")
            .is_err());

        assert_eq!(
            registry
                .execute(command(Operation::GlobalNews, None))
                .unwrap()
                .provider,
            "WallstreetCn"
        );
        assert_eq!(
            registry
                .execute(command(Operation::GlobalNews, Some("Eastmoney")))
                .unwrap()
                .provider,
            "Eastmoney"
        );
    }

    #[test]
    fn unpinned_realtime_quotes_returns_the_first_data_bearing_provider() {
        let (started_tx, started_rx) = mpsc::channel();
        let started_rx = Arc::new(Mutex::new(started_rx));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Slow".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    started_tx.send(()).unwrap();
                    thread::sleep(Duration::from_millis(500));
                    Ok(QueryResult {
                        provider: "Slow".to_owned(),
                        batch_id: "slow-batch".to_owned(),
                        complete: true,
                        observed_at: "2026-09-15T01:30:00Z".to_owned(),
                        source_at: Some("2026-09-15T01:30:00Z".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Fast".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    started_rx.lock().unwrap().recv().unwrap();
                    Ok(QueryResult {
                        provider: "Fast".to_owned(),
                        batch_id: "fast-batch".to_owned(),
                        complete: false,
                        observed_at: "2026-09-15T01:30:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::RealtimeQuotes, None))
            .unwrap();

        assert_eq!(result.provider, "Fast");
        assert!(!result.complete);
        assert_eq!(result.records.len(), 1);
    }

    #[test]
    fn default_limit_pool_route_retries_only_retryable_provider_failure() {
        let first_calls = Arc::new(AtomicUsize::new(0));
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        let first_seen = first_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    first_seen.fetch_add(1, Ordering::SeqCst);
                    Err(ServiceError::Unavailable {
                        operation: Operation::LimitPools,
                        reason: "temporary outage".to_owned(),
                    })
                },
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Secondary".to_owned(),
                        batch_id: "batch-secondary".to_owned(),
                        complete: true,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: Vec::new(),
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap();
        assert_eq!(result.provider, "Secondary");
        assert_eq!(first_calls.load(Ordering::SeqCst), 1);
        assert_eq!(second_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn verified_empty_limit_pool_does_not_fall_through_to_another_provider() {
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Ok(QueryResult {
                        provider: "Primary".to_owned(),
                        batch_id: "batch-empty".to_owned(),
                        complete: true,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: Vec::new(),
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    unreachable!("verified-empty is a terminal successful market state")
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap();
        assert!(result.records.is_empty());
        assert_eq!(result.provider, "Primary");
        assert_eq!(second_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn truncated_limit_pool_falls_through_to_a_complete_provider() {
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Ok(QueryResult {
                        provider: "Primary".to_owned(),
                        batch_id: "batch-partial".to_owned(),
                        complete: false,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Secondary".to_owned(),
                        batch_id: "batch-whole".to_owned(),
                        complete: true,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap();
        assert_eq!(result.provider, "Secondary");
        assert_eq!(result.batch_id, "batch-whole");
        assert!(result.complete);
        assert_eq!(second_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn every_truncated_limit_pool_reports_an_exhausted_route() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Primary", "Secondary"] {
            registry
                .register_handler(
                    Capability {
                        operation: Operation::LimitPools,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: provider.to_owned(),
                        exact_scope: "exact-date limit pool".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    move |_| {
                        Ok(QueryResult {
                            provider: provider.to_owned(),
                            batch_id: format!("batch-{provider}"),
                            complete: false,
                            observed_at: "2026-09-03T01:20:00Z".to_owned(),
                            source_at: Some("2026-09-03".to_owned()),
                            records: vec![payload()],
                            repository_admitted: true,
                            diagnostic_blocker: None,
                        })
                    },
                )
                .unwrap();
        }

        let error = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap_err();
        let ServiceError::ProviderRouteFailure {
            exhausted,
            attempts,
            ..
        } = error
        else {
            panic!("expected a safe provider route failure");
        };
        assert!(exhausted);
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].provider(), "Primary");
        assert_eq!(attempts[1].provider(), "Secondary");
        assert!(attempts
            .iter()
            .all(|attempt| attempt.reason_code() == "response_invalid" && !attempt.retryable()));
    }

    #[test]
    fn scope_declining_limit_pool_falls_through_to_a_serving_provider() {
        let third_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date lower pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Err(ServiceError::Unsupported {
                        operation: Operation::LimitPools,
                        reason: "primary serves only the upper-limit pool".to_owned(),
                    })
                },
            )
            .unwrap();
        let third_seen = third_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date lower pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    third_seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Secondary".to_owned(),
                        batch_id: "batch-lower".to_owned(),
                        complete: true,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap();
        assert_eq!(result.provider, "Secondary");
        assert_eq!(third_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn scope_every_limit_pool_provider_declines_stays_unsupported() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Primary", "Secondary"] {
            registry
                .register_handler(
                    Capability {
                        operation: Operation::LimitPools,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: provider.to_owned(),
                        exact_scope: "exact-date upper pool".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    |_| {
                        Err(ServiceError::Unsupported {
                            operation: Operation::LimitPools,
                            reason: "no production source exposes this pool family".to_owned(),
                        })
                    },
                )
                .unwrap();
        }

        assert!(matches!(
            registry.execute(command(Operation::LimitPools, None)),
            Err(ServiceError::Unsupported { .. })
        ));
    }

    #[test]
    fn explicit_limit_pool_provider_never_falls_through() {
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Err(ServiceError::Unavailable {
                        operation: Operation::LimitPools,
                        reason: "temporary outage".to_owned(),
                    })
                },
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    unreachable!("an explicit Provider must not fall through")
                },
            )
            .unwrap();

        assert!(matches!(
            registry.execute(command(Operation::LimitPools, Some("Primary"))),
            Err(ServiceError::Unavailable { .. })
        ));
        assert_eq!(second_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn source_precondition_limit_pool_falls_through_to_an_attesting_provider() {
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Err(ServiceError::FailedPrecondition(
                        "limit-pool source date does not match the requested date".to_owned(),
                    ))
                },
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Secondary".to_owned(),
                        batch_id: "batch-upper".to_owned(),
                        complete: true,
                        observed_at: "2026-09-03T01:20:00Z".to_owned(),
                        source_at: Some("2026-09-03".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        // A candidate whose own source has not published the requested date is
        // speaking for itself rather than for the request, so it must not deny
        // the caller the candidate that can attest that date.
        let result = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap();
        assert_eq!(result.provider, "Secondary");
        assert!(result.complete);
        assert_eq!(second_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn every_source_precondition_limit_pool_reports_an_exhausted_route() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Primary", "Secondary"] {
            registry
                .register_handler(
                    Capability {
                        operation: Operation::LimitPools,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: provider.to_owned(),
                        exact_scope: "exact-date limit pool".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    |_| {
                        Err(ServiceError::FailedPrecondition(
                            "limit-pool source date does not match the requested date".to_owned(),
                        ))
                    },
                )
                .unwrap();
        }

        // A date no candidate can attest is an exhausted route, not a scope
        // decline: every candidate was tried, and the caller keeps the bounded
        // attempt trace that proves it.
        let error = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap_err();
        let ServiceError::ProviderRouteFailure {
            exhausted,
            attempts,
            ..
        } = error
        else {
            panic!("expected a safe provider route failure");
        };
        assert!(exhausted);
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].provider(), "Primary");
        assert_eq!(attempts[1].provider(), "Secondary");
        for attempt in &attempts {
            assert_eq!(attempt.reason_code(), "source_precondition");
            assert!(!attempt.retryable());
        }
    }

    #[test]
    fn invalid_request_limit_pool_failure_stops_the_route() {
        let second_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Primary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| Err(ServiceError::InvalidRequest("bad request".to_owned())),
            )
            .unwrap();
        let second_seen = second_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::LimitPools,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Secondary".to_owned(),
                    exact_scope: "exact-date limit pool".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    second_seen.fetch_add(1, Ordering::SeqCst);
                    unreachable!("a request fault must stop the route")
                },
            )
            .unwrap();

        // The date-decline advance must not widen into "every non-retryable
        // failure advances": a request fault is still the request's fault.
        let error = registry
            .execute(command(Operation::LimitPools, None))
            .unwrap_err();
        let ServiceError::ProviderRouteFailure {
            exhausted,
            attempts,
            ..
        } = error
        else {
            panic!("expected a safe provider route failure");
        };
        assert!(!exhausted);
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].reason_code(), "invalid_request");
        assert!(!attempts[0].retryable());
        assert_eq!(second_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn invalid_json_and_runtime_promotion_are_rejected() {
        assert!(matches!(
            CanonicalPayload::new("x", 1, b"not-json".to_vec(), 100),
            Err(ServiceError::InvalidRequest(_))
        ));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        assert!(matches!(
            registry.register_unavailable(Capability {
                operation: Operation::Trades,
                repository_admitted: false,
                runtime_available: true,
                provider: "Tdx".to_owned(),
                exact_scope: "trades".to_owned(),
                blocker: Some("not admitted".to_owned()),
                diagnostic_available: false,
            }),
            Err(ServiceError::InvalidRequest(_))
        ));
    }

    #[test]
    fn multiple_realtime_quote_providers_are_selectable_and_unpinned_race_is_bounded() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Tencent", "Sina"] {
            let returned_provider = provider.to_owned();
            registry
                .register_handler(
                    Capability {
                        operation: Operation::RealtimeQuotes,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: provider.to_owned(),
                        exact_scope: "A-share quote".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    move |_| {
                        Ok(QueryResult {
                            provider: returned_provider.clone(),
                            batch_id: "batch-1".to_owned(),
                            complete: true,
                            observed_at: "2026-08-14T00:00:00Z".to_owned(),
                            source_at: None,
                            records: vec![payload()],
                            repository_admitted: true,
                            diagnostic_blocker: None,
                        })
                    },
                )
                .unwrap();
        }

        let unpinned = registry
            .execute(command(Operation::RealtimeQuotes, None))
            .unwrap();
        assert!(matches!(unpinned.provider.as_str(), "Tencent" | "Sina"));
        assert_eq!(
            registry
                .execute(command(Operation::RealtimeQuotes, Some("Sina")))
                .unwrap()
                .provider,
            "Sina"
        );
        assert_eq!(
            registry
                .capabilities()
                .iter()
                .filter(|capability| capability.operation == Operation::RealtimeQuotes)
                .count(),
            2
        );
    }

    #[test]
    fn provider_local_invalid_request_does_not_abort_realtime_quote_race() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "VenueOnly".to_owned(),
                    exact_scope: "single-venue equity quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    Err(ServiceError::InvalidRequest(
                        "provider requires one venue".to_owned(),
                    ))
                },
            )
            .unwrap();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "General".to_owned(),
                    exact_scope: "cross-venue equity quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                |_| {
                    thread::sleep(Duration::from_millis(25));
                    Ok(QueryResult {
                        provider: "General".to_owned(),
                        batch_id: "general".to_owned(),
                        complete: true,
                        observed_at: "2026-09-15T08:00:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let result = registry
            .execute(command(Operation::RealtimeQuotes, None))
            .unwrap();

        assert_eq!(result.provider, "General");
    }

    #[test]
    fn concurrent_unpinned_realtime_quote_requests_fail_with_provider_busy() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        let seen = calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Tencent".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    seen.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(200));
                    Ok(QueryResult {
                        provider: "Tencent".to_owned(),
                        batch_id: "batch-1".to_owned(),
                        complete: true,
                        observed_at: "2026-09-17T00:00:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let registry = Arc::new(registry);
        let first_registry = registry.clone();
        let first =
            thread::spawn(move || first_registry.execute(command(Operation::RealtimeQuotes, None)));
        while calls.load(Ordering::SeqCst) == 0 {
            thread::yield_now();
        }
        let second = registry.execute(command(Operation::RealtimeQuotes, None));
        let first = first.join().unwrap();

        assert!(first.is_ok(), "first request should win the race");
        let ServiceError::ProviderRouteFailure { attempts, .. } = second.unwrap_err() else {
            panic!("second concurrent request should fail the route");
        };
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].reason_code(), "provider_busy");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "second request never reached the provider"
        );
    }

    #[test]
    fn failed_realtime_quote_race_reports_attempts_in_registration_order() {
        let mut registry = OperationRegistry::all_unadmitted("missing");
        for provider in ["Slow", "Fast"] {
            registry
                .register_handler(
                    Capability {
                        operation: Operation::RealtimeQuotes,
                        repository_admitted: true,
                        runtime_available: true,
                        provider: provider.to_owned(),
                        exact_scope: "A-share quote".to_owned(),
                        blocker: None,
                        diagnostic_available: false,
                    },
                    move |_| {
                        if provider == "Slow" {
                            thread::sleep(Duration::from_millis(50));
                        }
                        Err(ServiceError::Unavailable {
                            operation: Operation::RealtimeQuotes,
                            reason: "temporary outage".to_owned(),
                        })
                    },
                )
                .unwrap();
        }

        let error = registry
            .execute(command(Operation::RealtimeQuotes, None))
            .unwrap_err();
        let ServiceError::ProviderRouteFailure {
            exhausted,
            attempts,
            ..
        } = error
        else {
            panic!("expected safe provider attempts");
        };
        assert!(exhausted);
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].provider(), "Slow");
        assert_eq!(attempts[1].provider(), "Fast");
        assert!(attempts.iter().all(ProviderAttempt::retryable));
    }

    #[test]
    fn a_losing_realtime_quote_provider_has_only_one_detached_call() {
        let slow_calls = Arc::new(AtomicUsize::new(0));
        let fast_calls = Arc::new(AtomicUsize::new(0));
        let mut registry = OperationRegistry::all_unadmitted("missing");
        let slow_seen = slow_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Slow".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    slow_seen.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(500));
                    Ok(QueryResult {
                        provider: "Slow".to_owned(),
                        batch_id: "slow".to_owned(),
                        complete: true,
                        observed_at: "2026-09-15T01:30:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        let slow_started = slow_calls.clone();
        let fast_seen = fast_calls.clone();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Fast".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    while slow_started.load(Ordering::SeqCst) == 0 {
                        thread::yield_now();
                    }
                    fast_seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Fast".to_owned(),
                        batch_id: "fast".to_owned(),
                        complete: true,
                        observed_at: "2026-09-15T01:30:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        for _ in 0..2 {
            let result = registry
                .execute(command(Operation::RealtimeQuotes, None))
                .unwrap();
            assert_eq!(result.provider, "Fast");
        }
        assert_eq!(slow_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fast_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn default_skips_diagnostic_and_explicit_diagnostic_never_falls_through() {
        let diagnostic_calls = Arc::new(AtomicUsize::new(0));
        let admitted_calls = Arc::new(AtomicUsize::new(0));
        let seen_diagnostic = diagnostic_calls.clone();
        let seen_admitted = admitted_calls.clone();
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_diagnostic_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: false,
                    runtime_available: false,
                    provider: "EmQuant".to_owned(),
                    exact_scope: "entitlement-dependent quote diagnostic".to_owned(),
                    blocker: Some("quote entitlement is unproved".to_owned()),
                    diagnostic_available: false,
                },
                move |_| {
                    seen_diagnostic.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "EmQuant".to_owned(),
                        batch_id: "emquant-diagnostic".to_owned(),
                        complete: true,
                        observed_at: "2026-08-22T00:00:00Z".to_owned(),
                        source_at: None,
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        registry
            .register_handler(
                Capability {
                    operation: Operation::RealtimeQuotes,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Tencent".to_owned(),
                    exact_scope: "A-share quote".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_| {
                    seen_admitted.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Tencent".to_owned(),
                        batch_id: "tencent-admitted".to_owned(),
                        complete: true,
                        observed_at: "2026-08-22T00:00:00Z".to_owned(),
                        source_at: Some("2026-08-22T00:00:00Z".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let default_result = registry
            .execute(command(Operation::RealtimeQuotes, None))
            .unwrap();
        assert_eq!(default_result.provider, "Tencent");
        assert_eq!(diagnostic_calls.load(Ordering::SeqCst), 0);
        assert_eq!(admitted_calls.load(Ordering::SeqCst), 1);

        let diagnostic = command(Operation::RealtimeQuotes, Some("EmQuant"));
        assert!(matches!(
            registry.execute(diagnostic.clone()),
            Err(ServiceError::Unsupported { .. })
        ));
        assert_eq!(diagnostic_calls.load(Ordering::SeqCst), 0);
        assert_eq!(admitted_calls.load(Ordering::SeqCst), 1);

        let diagnostic_result = registry
            .execute(diagnostic.with_unadmitted_access(true))
            .unwrap();
        assert_eq!(diagnostic_result.provider, "EmQuant");
        assert!(!diagnostic_result.repository_admitted);
        assert!(!diagnostic_result.complete);
        assert_eq!(diagnostic_calls.load(Ordering::SeqCst), 1);
        assert_eq!(admitted_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn diagnostic_handler_requires_explicit_opt_in_and_never_promotes_admission() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_diagnostic_handler(
                Capability {
                    operation: Operation::TechnicalBars,
                    repository_admitted: false,
                    runtime_available: false,
                    provider: "Baidu".to_owned(),
                    exact_scope: "diagnostic daily technical bars".to_owned(),
                    blocker: Some("continuity evidence missing".to_owned()),
                    diagnostic_available: false,
                },
                move |_| {
                    seen.fetch_add(1, Ordering::SeqCst);
                    Ok(QueryResult {
                        provider: "Baidu".to_owned(),
                        batch_id: "batch-diagnostic".to_owned(),
                        complete: true,
                        observed_at: "2026-08-15T00:00:00Z".to_owned(),
                        source_at: Some("2026-08-14".to_owned()),
                        records: vec![payload()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();

        let command = command(Operation::TechnicalBars, Some("Baidu"));
        assert!(matches!(
            registry.execute(command.clone()),
            Err(ServiceError::Unsupported { .. })
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let result = registry
            .execute(command.with_unadmitted_access(true))
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!result.repository_admitted);
        assert!(!result.complete);
        assert_eq!(
            result.diagnostic_blocker.as_deref(),
            Some("continuity evidence missing")
        );
        assert!(registry
            .capabilities()
            .iter()
            .any(
                |capability| capability.operation == Operation::TechnicalBars
                    && capability.diagnostic_available
            ));
    }
}

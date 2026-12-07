use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use magic_market_grpc_contracts::v1;
use magic_market_grpc_contracts::{CANONICAL_JSON_CONTENT_TYPE, PROTOCOL_VERSION};
use magic_market_service::{
    BlockingQueryGateway, CanonicalPayload, Operation, ProviderAttempt, ProviderFailureKind,
    QueryCommand, ServiceError,
};
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tonic::metadata::{MetadataMap, MetadataValue};
use tonic::{Code, Request, Response, Status};

use crate::events::EventHub;
use crate::logging::{self, Level};
use crate::observability::{QueryOutcome, RuntimeObservability};

const ERROR_DETAIL_METADATA_KEY: &str = "magic-error-detail-bin";
const MAX_PROVIDER_ATTEMPTS: usize = 16;

/// TDX block-file and F10 families are the slow path (hundreds of ms to
/// seconds per call against one shared upstream pool). They get their own
/// small semaphore so they cannot starve fast HTTP providers out of the
/// shared blocking pool. Sized from the 2026-10-19 measurements: four
/// concurrent block-file downloads already contend at the TDX servers.
pub(crate) const TDX_CONCURRENCY_LIMIT: usize = 4;

/// Consecutive connect-class TDX hq failures that flip the channel degraded
/// (Gate A 2026-10-15, tdx-hq-degraded D2).
const HQ_DEGRADED_FAILURE_THRESHOLD: u32 = 3;
/// Flap suppression: a re-degradation inside this window after a degraded
/// broadcast is logged but not re-broadcast (D2).
const HQ_DEGRADED_EMIT_COOLDOWN: Duration = Duration::from_secs(5 * 60);

/// TDX hq (quote-channel) health, driven ONLY by real request outcomes — no
/// probing traffic is added (the 2026-10-14/15 outage was rate-limit-class;
/// extra load makes it worse). Tracks consecutive connect-class failures and
/// the degraded/recovered transitions broadcast on the server-internal lane.
#[derive(Default)]
struct HqHealth {
    consecutive_failures: u32,
    first_failure_at: Option<Instant>,
    degraded: bool,
    degraded_since: Option<Instant>,
    last_error: String,
    last_degraded_emit: Option<Instant>,
}

#[derive(Clone)]
pub(crate) struct GrpcApplication<G> {
    gateway: Arc<G>,
    maximum_payload_bytes: usize,
    unary: Arc<Semaphore>,
    blocking: Arc<Semaphore>,
    tdx: Arc<Semaphore>,
    blocking_deadline: Duration,
    observability: Arc<RuntimeObservability>,
    unary_concurrency_limit: usize,
    blocking_concurrency_limit: usize,
    degradation_hub: Option<Arc<EventHub>>,
    hq_health: Arc<Mutex<HqHealth>>,
}

impl<G> GrpcApplication<G>
where
    G: BlockingQueryGateway,
{
    pub(crate) fn new(
        gateway: Arc<G>,
        maximum_payload_bytes: usize,
        unary_concurrency: usize,
        blocking_concurrency: usize,
        blocking_deadline: Duration,
        degradation_hub: Option<Arc<EventHub>>,
    ) -> Result<Self, &'static str> {
        if maximum_payload_bytes == 0
            || unary_concurrency == 0
            || blocking_concurrency == 0
            || blocking_deadline.is_zero()
        {
            return Err("gRPC application limits must be positive");
        }
        Ok(Self {
            gateway,
            maximum_payload_bytes,
            unary: Arc::new(Semaphore::new(unary_concurrency)),
            blocking: Arc::new(Semaphore::new(blocking_concurrency)),
            tdx: Arc::new(Semaphore::new(TDX_CONCURRENCY_LIMIT)),
            blocking_deadline,
            observability: Arc::new(RuntimeObservability::new()),
            unary_concurrency_limit: unary_concurrency,
            blocking_concurrency_limit: blocking_concurrency,
            degradation_hub,
            hq_health: Arc::new(Mutex::new(HqHealth::default())),
        })
    }

    /// Emits per-operation counters on the structured log lane once a minute.
    /// This is the latency-attribution side channel: `GetHealth` carries only
    /// global counters because its proto is a frozen contract.
    pub(crate) fn log_operation_metrics(&self) {
        for (operation, count, total_micros, max_micros) in self.observability.operation_metrics() {
            logging::event(
                Level::Info,
                "grpc_metrics",
                "query_metrics",
                format_args!(
                    "operation={} count={} average_ms={:.1} max_ms={:.1}",
                    operation.as_str(),
                    count,
                    total_micros as f64 / count as f64 / 1000.0,
                    max_micros as f64 / 1000.0
                ),
            );
        }
    }

    async fn query(
        &self,
        operation: Operation,
        request: Request<v1::QueryRequest>,
    ) -> Result<Response<v1::QueryResponse>, Status> {
        let observation = self.observability.observe_query(operation);
        let request_id = request
            .get_ref()
            .context
            .as_ref()
            .map(|context| context.request_id.clone())
            .unwrap_or_default();
        let result = self.query_inner(operation, request).await;
        let outcome = match result.as_ref().err().map(Status::code) {
            None => QueryOutcome::Succeeded,
            Some(Code::ResourceExhausted) => QueryOutcome::Rejected,
            Some(Code::DeadlineExceeded) => QueryOutcome::TimedOut,
            Some(_) => QueryOutcome::Failed,
        };
        observation.finish(outcome);
        if let Err(status) = result.as_ref() {
            // 2026-10-20 auction window: ten op 61 `provider_response_invalid`
            // replies reached the client with a correctly encoded ErrorDetail
            // trailer while the per-arm records below left no line at all in
            // the server log. The seam is the one place every refusal passes
            // through, so it records the fact even when an arm's own record is
            // missing. Caller-owned `InvalidArgument` stays unlogged (BR-057).
            if status.code() != Code::InvalidArgument {
                log_query_failure(&request_id, operation, status);
            }
        }
        result
    }

    async fn query_inner(
        &self,
        operation: Operation,
        request: Request<v1::QueryRequest>,
    ) -> Result<Response<v1::QueryResponse>, Status> {
        let request = request.into_inner();
        magic_market_grpc_contracts::validate_query_request(&request, self.maximum_payload_bytes)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let context = request
            .context
            .ok_or_else(|| Status::invalid_argument("request context is required"))?;
        let payload = request
            .payload
            .ok_or_else(|| Status::invalid_argument("request payload is required"))?;
        let request_payload_data = payload.data.clone();
        let payload = CanonicalPayload::new(
            payload.schema,
            payload.schema_version,
            payload.data,
            self.maximum_payload_bytes,
        )
        .map_err(|error| status_from_error(&context.request_id, operation, error))?;
        // An explicit Eastmoney board-constituent route is a fast HTTP family,
        // not a TDX block-file read, so it must not consume the small TDX pool.
        let eastmoney_board_constituents =
            operation == Operation::BoardConstituents && request.preferred_provider == "Eastmoney";
        let command = QueryCommand::new(
            context.request_id.clone(),
            operation,
            Some(request.preferred_provider),
            payload,
        )
        .map(|command| command.with_unadmitted_access(request.allow_unadmitted))
        .map_err(|error| status_from_error(&context.request_id, operation, error))?;

        let _unary_permit = self
            .unary
            .clone()
            .try_acquire_owned()
            .map_err(|_| Status::resource_exhausted("unary concurrency is exhausted"))?;
        // TDX block-file/F10 families draw from their own small pool; every
        // other operation keeps the shared blocking pool. Both stay fail-fast
        // (try_acquire), preserving the existing ResourceExhausted contract
        // instead of turning bursts into unbounded queueing.
        let pool_permit = if operation_uses_tdx_pool(operation) && !eastmoney_board_constituents {
            self.tdx
                .clone()
                .try_acquire_owned()
                .map_err(|_| Status::resource_exhausted("tdx concurrency is exhausted"))?
        } else {
            self.blocking
                .clone()
                .try_acquire_owned()
                .map_err(|_| Status::resource_exhausted("blocking concurrency is exhausted"))?
        };
        let gateway = self.gateway.clone();
        let request_id = context.request_id;
        let task = tokio::task::spawn_blocking(move || {
            // A timed-out blocking call cannot be force-cancelled. Keep the
            // blocking permit with the worker so abandoned work remains
            // bounded, while the request-scoped unary permit is released as
            // soon as the client-facing deadline expires.
            let _pool_permit = pool_permit;
            gateway.execute(command)
        });
        let result = tokio::time::timeout(self.blocking_deadline, task)
            .await
            .map_err(|_| Status::deadline_exceeded("blocking provider deadline exceeded"))?
            .map_err(|_| {
                // A panicked or cancelled Provider worker is the one INTERNAL
                // that never reaches status_from_error, so it needs its own
                // record to be diagnosable at all.
                log_service_failure(&request_id, operation, "blocking_worker");
                Status::internal("blocking provider worker failed")
            })?;
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                // Gate A 2026-10-15 (tdx-hq-degraded D1a): connect-class TDX
                // failures feed the hq health state machine; every other
                // error keeps the existing mapping untouched.
                self.note_hq_connect_failure(&error).await;
                return Err(status_from_error(&request_id, operation, error));
            }
        };

        // A TDX-served success is the only recovery signal: successes from
        // other providers say nothing about hq reachability (D3a).
        self.note_hq_served(&result.provider).await;

        if operation == Operation::T0Evidence && !result.complete {
            self.record_t0_evidence_degradation(&result, &request_payload_data)
                .await;
        }

        Ok(Response::new(v1::QueryResponse {
            request_id,
            operation: grpc_operation(operation) as i32,
            admission: if result.repository_admitted {
                v1::AdmissionState::Admitted as i32
            } else {
                v1::AdmissionState::Unadmitted as i32
            },
            selected_provider: result.provider,
            batch_id: result.batch_id,
            complete: result.complete,
            observed_at: result.observed_at,
            source_at: result.source_at.unwrap_or_default(),
            records: result
                .records
                .into_iter()
                .map(|record| {
                    let (schema, schema_version, data) = record.into_parts();
                    v1::CanonicalPayload {
                        schema,
                        schema_version,
                        content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                        data,
                    }
                })
                .collect(),
            diagnostic_blocker: result.diagnostic_blocker.unwrap_or_default(),
        }))
    }
}

impl<G> GrpcApplication<G>
where
    G: BlockingQueryGateway,
{
    /// BR-050 side channel: a T0Evidence bundle with degraded (but truthful)
    /// evidence is published successfully with complete=false; the degradation
    /// itself is logged here and pushed to event subscribers when the hub is
    /// wired. The v2 response schema and digest stay untouched.
    async fn record_t0_evidence_degradation(
        &self,
        result: &magic_market_service::QueryResult,
        request_payload_data: &[u8],
    ) {
        let instrument = first_t0_instrument(request_payload_data).unwrap_or_default();
        logging::event(
            Level::Warn,
            "grpc_query",
            "t0_evidence_degraded",
            format_args!(
                "batch_id={} instrument={} observed_at={} detail=quote/book evidence degraded; structurally absent fields: security_name, source_at",
                result.batch_id, instrument, result.observed_at
            ),
        );
        let Some(hub) = &self.degradation_hub else {
            return;
        };
        if instrument.is_empty() {
            return;
        }
        let data = serde_json::to_vec(&serde_json::json!({
            "operation": "T0Evidence",
            "batch_id": result.batch_id,
            "observed_at": result.observed_at,
            "evidence_path": "tdx_public_range",
            "structurally_absent_fields": ["security_name", "source_at"],
            "detail": "bundle published with complete=false; per-field issues recorded in server log",
        }))
        .unwrap_or_default();
        let event = v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: format!("t0-degraded-{}", result.batch_id),
            cursor: Some(v1::EventCursor {
                generation: "server-internal".to_owned(),
                sequence: 0,
            }),
            event_kind: "t0_evidence_degraded".to_owned(),
            provider: "LocalAnalysis".to_owned(),
            instrument,
            observed_at: result.observed_at.clone(),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "tdx.t0_evidence_degradation.v1".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data,
            }),
        };
        if let Err(error) = hub.publish_local(event).await {
            logging::event(
                Level::Warn,
                "grpc_query",
                "t0_evidence_degradation_unpublished",
                format_args!("detail={error}"),
            );
        }
    }

    fn lock_hq_health(&self) -> std::sync::MutexGuard<'_, HqHealth> {
        self.hq_health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Record one connect-class TDX hq failure (D1a/D2). Only these count:
    /// unavailable errors from other providers say nothing about hq and do
    /// not reset the streak either. Reaching the threshold flips the state
    /// to degraded and broadcasts once; a re-degradation inside the cooldown
    /// is logged but not re-broadcast (flap suppression).
    async fn note_hq_connect_failure(&self, error: &ServiceError) {
        let Some(reason) = tdx_hq_connect_reason(error) else {
            return;
        };
        let now = Instant::now();
        let (entered, emit, consecutive, window_ms, last_error) = {
            let mut health = self.lock_hq_health();
            health.consecutive_failures = health.consecutive_failures.saturating_add(1);
            let first = *health.first_failure_at.get_or_insert(now);
            health.last_error = reason.to_owned();
            let entered =
                !health.degraded && health.consecutive_failures >= HQ_DEGRADED_FAILURE_THRESHOLD;
            let mut emit = false;
            if entered {
                health.degraded = true;
                health.degraded_since = Some(now);
                emit = health
                    .last_degraded_emit
                    .map(|at| now.duration_since(at) >= HQ_DEGRADED_EMIT_COOLDOWN)
                    .unwrap_or(true);
                if emit {
                    health.last_degraded_emit = Some(now);
                }
            }
            (
                entered,
                emit,
                health.consecutive_failures,
                now.duration_since(first).as_millis() as u64,
                health.last_error.clone(),
            )
        };
        if !entered {
            return;
        }
        if !emit {
            logging::event(
                Level::Info,
                "grpc_query",
                "tdx_hq_degraded_suppressed",
                format_args!(
                    "detail=re-degraded within cooldown of {}s",
                    HQ_DEGRADED_EMIT_COOLDOWN.as_secs()
                ),
            );
            return;
        }
        logging::event(
            Level::Warn,
            "grpc_query",
            "tdx_hq_degraded",
            format_args!(
                "consecutive_failures={consecutive} window_ms={window_ms} last_error={last_error}"
            ),
        );
        let Some(hub) = &self.degradation_hub else {
            return;
        };
        let millis = unix_ms_now();
        let data = serde_json::to_vec(&serde_json::json!({
            "schema": "tdx.hq_degradation.v1",
            "consecutive_failures": consecutive,
            "window_ms": window_ms,
            "last_error": last_error,
            "affected_hint": "tdx-only operations (hq quotes, bars, T0 evidence)",
        }))
        .unwrap_or_default();
        let event = v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: format!("tdx-hq-degraded-{millis}"),
            cursor: Some(v1::EventCursor {
                generation: "server-internal".to_owned(),
                sequence: 0,
            }),
            event_kind: "tdx_hq_degraded".to_owned(),
            provider: "LocalAnalysis".to_owned(),
            instrument: "MARKET".to_owned(),
            observed_at: format!("unix-ms:{millis}"),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "tdx.hq_degradation.v1".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data,
            }),
        };
        if let Err(error) = hub.publish_local(event).await {
            logging::event(
                Level::Warn,
                "grpc_query",
                "tdx_hq_degradation_unpublished",
                format_args!("detail={error}"),
            );
        }
    }

    /// A TDX-served success is the recovery signal (D3a): emit once when the
    /// state was degraded and reset the streak; successes served by any other
    /// provider are ignored.
    async fn note_hq_served(&self, provider: &str) {
        if provider != "Tdx" {
            return;
        }
        let now = Instant::now();
        let (outage_ms, last_error) = {
            let mut health = self.lock_hq_health();
            health.consecutive_failures = 0;
            health.first_failure_at = None;
            if !health.degraded {
                return;
            }
            health.degraded = false;
            let outage_ms = health
                .degraded_since
                .take()
                .map(|at| now.duration_since(at).as_millis() as u64)
                .unwrap_or(0);
            let last_error = std::mem::take(&mut health.last_error);
            (outage_ms, last_error)
        };
        logging::event(
            Level::Info,
            "grpc_query",
            "tdx_hq_recovered",
            format_args!("outage_ms={outage_ms} last_error={last_error}"),
        );
        let Some(hub) = &self.degradation_hub else {
            return;
        };
        let millis = unix_ms_now();
        let data = serde_json::to_vec(&serde_json::json!({
            "schema": "tdx.hq_recovered.v1",
            "outage_ms": outage_ms,
            "last_error": last_error,
        }))
        .unwrap_or_default();
        let event = v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: format!("tdx-hq-recovered-{millis}"),
            cursor: Some(v1::EventCursor {
                generation: "server-internal".to_owned(),
                sequence: 0,
            }),
            event_kind: "tdx_hq_recovered".to_owned(),
            provider: "LocalAnalysis".to_owned(),
            instrument: "MARKET".to_owned(),
            observed_at: format!("unix-ms:{millis}"),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "tdx.hq_recovered.v1".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data,
            }),
        };
        if let Err(error) = hub.publish_local(event).await {
            logging::event(
                Level::Warn,
                "grpc_query",
                "tdx_hq_recovery_unpublished",
                format_args!("detail={error}"),
            );
        }
    }
}

fn first_t0_instrument(request_payload_data: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(request_payload_data).ok()?;
    let first = value.get("instruments")?.as_array()?.first()?;
    let code = first.get("code")?.as_str()?;
    let exchange = first.get("exchange")?.as_str()?;
    Some(format!("{code}.{exchange}"))
}

fn validate_context(context: Option<&v1::RequestContext>) -> Result<&v1::RequestContext, Status> {
    let context = context.ok_or_else(|| Status::invalid_argument("request context is required"))?;
    if context.protocol_version != PROTOCOL_VERSION {
        return Err(Status::invalid_argument("unsupported protocol version"));
    }
    if context.request_id.trim().is_empty() {
        return Err(Status::invalid_argument("request_id is required"));
    }
    Ok(context)
}

#[tonic::async_trait]
impl<G> v1::system_service_server::SystemService for GrpcApplication<G>
where
    G: BlockingQueryGateway,
{
    async fn get_capabilities(
        &self,
        request: Request<v1::CapabilitiesRequest>,
    ) -> Result<Response<v1::CapabilitiesResponse>, Status> {
        let request = request.into_inner();
        let context = validate_context(request.context.as_ref())?;
        let capabilities = self
            .gateway
            .capabilities()
            .into_iter()
            .map(|capability| v1::Capability {
                operation: grpc_operation(capability.operation) as i32,
                repository_admission: if capability.repository_admitted {
                    v1::AdmissionState::Admitted as i32
                } else {
                    v1::AdmissionState::Unadmitted as i32
                },
                runtime_available: capability.runtime_available,
                provider: capability.provider,
                exact_scope: capability.exact_scope,
                blocker: capability.blocker.unwrap_or_default(),
                diagnostic_available: capability.diagnostic_available,
            })
            .collect();
        Ok(Response::new(v1::CapabilitiesResponse {
            request_id: context.request_id.clone(),
            capabilities,
        }))
    }

    async fn get_health(
        &self,
        request: Request<v1::HealthRequest>,
    ) -> Result<Response<v1::HealthResponse>, Status> {
        let request = request.into_inner();
        let context = validate_context(request.context.as_ref())?;
        let ready = self
            .gateway
            .capabilities()
            .iter()
            .any(|capability| capability.repository_admitted && capability.runtime_available);
        let observability = self.observability.snapshot();
        Ok(Response::new(v1::HealthResponse {
            request_id: context.request_id.clone(),
            live: true,
            ready,
            state: if ready {
                "ready".to_owned()
            } else {
                "serving_fail_closed".to_owned()
            },
            observability: Some(v1::RuntimeObservability {
                process_started_at_unix_ms: observability.process_started_at_unix_ms,
                uptime_millis: observability.uptime_millis,
                query_started: observability.query_started,
                query_succeeded: observability.query_succeeded,
                query_failed: observability.query_failed,
                query_cancelled: observability.query_cancelled,
                query_in_flight: observability.query_in_flight,
                query_rejected: observability.query_rejected,
                query_timed_out: observability.query_timed_out,
                query_duration_micros_total: observability.query_duration_micros_total,
                query_duration_micros_max: observability.query_duration_micros_max,
                unary_concurrency_limit: usize_to_u64(self.unary_concurrency_limit),
                unary_concurrency_available: usize_to_u64(self.unary.available_permits()),
                blocking_concurrency_limit: usize_to_u64(self.blocking_concurrency_limit),
                blocking_concurrency_available: usize_to_u64(self.blocking.available_permits()),
            }),
            build_identity: Some(build_identity().clone()),
        }))
    }
}

/// Operations served exclusively from the TDX block-file / F10 families.
/// `BoardMemberships` stays in the shared pool because its default route is
/// Eastmoney (fast); only an explicit `preferred_provider=Tdx` takes the slow
/// path there, and that single route does not justify shrinking its pool.
fn operation_uses_tdx_pool(operation: Operation) -> bool {
    matches!(
        operation,
        Operation::BoardDirectory
            | Operation::BoardConstituents
            | Operation::ConceptHits
            | Operation::SecurityProfiles
    )
}

fn build_identity() -> &'static v1::BuildIdentity {
    static IDENTITY: OnceLock<v1::BuildIdentity> = OnceLock::new();
    IDENTITY.get_or_init(|| {
        let contract_sha256 = sha256_hex(v1::FILE_DESCRIPTOR_SET);
        let (binary_sha256, identity_error) = std::env::current_exe()
            .map_err(|error| format!("current executable path is unavailable: {error}"))
            .and_then(|path| {
                std::fs::read(path)
                    .map_err(|error| format!("current executable bytes are unavailable: {error}"))
            })
            .map(|bytes| (sha256_hex(&bytes), String::new()))
            .unwrap_or_else(|error| (String::new(), error));
        v1::BuildIdentity {
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            source_revision: option_env!("MAGIC_MARKET_SOURCE_REVISION")
                .unwrap_or("unavailable")
                .to_owned(),
            contract_sha256,
            binary_sha256,
            identity_error,
        }
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn usize_to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

macro_rules! implement_query_service {
    ($($method:ident => $operation:ident),+ $(,)?) => {
        #[tonic::async_trait]
        impl<G> v1::market_data_service_server::MarketDataService for GrpcApplication<G>
        where
            G: BlockingQueryGateway,
        {
            $(
                async fn $method(
                    &self,
                    request: Request<v1::QueryRequest>,
                ) -> Result<Response<v1::QueryResponse>, Status> {
                    self.query(Operation::$operation, request).await
                }
            )+
        }
    };
}

implement_query_service! {
        historical_bars => HistoricalBars,
        minute_data => MinuteData,
        realtime_quotes => RealtimeQuotes,
        money_flows => MoneyFlows,
        order_books => OrderBooks,
        auctions => Auctions,
        trades => Trades,
        security_metadata => SecurityMetadata,
        global_indices => GlobalIndices,
        foreign_exchange => ForeignExchange,
        economic_calendar => EconomicCalendar,
        futures_delivery => FuturesDelivery,
        reference_rates => ReferenceRates,
        official_fx_fixings => OfficialFxFixings,
        economic_series => EconomicSeries,
        company_filings => CompanyFilings,
        global_news => GlobalNews,
        announcements => Announcements,
        market_announcements => MarketAnnouncements,
        investor_questions => InvestorQuestions,
        policy_documents => PolicyDocuments,
        security_profiles => SecurityProfiles,
        financial_statements => FinancialStatements,
        market_statistics => MarketStatistics,
        technical_bars => TechnicalBars,
        corporate_actions => CorporateActions,
        board_directory => BoardDirectory,
        board_constituents => BoardConstituents,
        board_memberships => BoardMemberships,
        research_reports => ResearchReports,
        research_documents => ResearchDocuments,
        consensus => Consensus,
        target_prices => TargetPrices,
        semantic_search => SemanticSearch,
        fund_flow_series => FundFlowSeries,
        board_flows => BoardFlows,
        margin_data => MarginData,
        block_trades => BlockTrades,
        holder_counts => HolderCounts,
        lockup_events => LockupEvents,
        dividend_plans => DividendPlans,
        post_close_flows => PostCloseFlows,
        northbound_daily => NorthboundDaily,
        limit_pools => LimitPools,
        strong_stock_reasons => StrongStockReasons,
        dragon_tiger => DragonTiger,
        market_dragon_tiger => MarketDragonTiger,
        dragon_tiger_discovery => DragonTigerDiscovery,
        market_rankings => MarketRankings,
        market_breadth => MarketBreadth,
        popularity => Popularity,
        concept_hits => ConceptHits,
        option_data => OptionData,
        provider_top_n_rankings => ProviderTopNRankings,
        instrument_news => InstrumentNews,
        index_quotes => IndexQuotes,
        intraday_shape => IntradayShape,
        t0_evidence => T0Evidence,
        outcome_daily_bars => OutcomeDailyBars,
        upper_limit_pool_review => UpperLimitPoolReview,
        current_auction_observations => CurrentAuctionObservations,
        economic_release_observations => EconomicReleaseObservations,
        economic_release_schedule => EconomicReleaseSchedule,
        official_publications => OfficialPublications,
        official_publication => OfficialPublication,
        trading_calendar => TradingCalendar,
        qualified_trading_facts => QualifiedTradingFacts,
        institutional_holdings => InstitutionalHoldings,
}

pub(crate) fn grpc_operation(operation: Operation) -> v1::Operation {
    match operation {
        Operation::HistoricalBars => v1::Operation::HistoricalBars,
        Operation::MinuteData => v1::Operation::MinuteData,
        Operation::RealtimeQuotes => v1::Operation::RealtimeQuotes,
        Operation::MoneyFlows => v1::Operation::MoneyFlows,
        Operation::OrderBooks => v1::Operation::OrderBooks,
        Operation::Auctions => v1::Operation::Auctions,
        Operation::Trades => v1::Operation::Trades,
        Operation::SecurityMetadata => v1::Operation::SecurityMetadata,
        Operation::GlobalIndices => v1::Operation::GlobalIndices,
        Operation::ForeignExchange => v1::Operation::ForeignExchange,
        Operation::EconomicCalendar => v1::Operation::EconomicCalendar,
        Operation::FuturesDelivery => v1::Operation::FuturesDelivery,
        Operation::ReferenceRates => v1::Operation::ReferenceRates,
        Operation::OfficialFxFixings => v1::Operation::OfficialFxFixings,
        Operation::EconomicSeries => v1::Operation::EconomicSeries,
        Operation::CompanyFilings => v1::Operation::CompanyFilings,
        Operation::GlobalNews => v1::Operation::GlobalNews,
        Operation::Announcements => v1::Operation::Announcements,
        Operation::MarketAnnouncements => v1::Operation::MarketAnnouncements,
        Operation::InvestorQuestions => v1::Operation::InvestorQuestions,
        Operation::PolicyDocuments => v1::Operation::PolicyDocuments,
        Operation::SecurityProfiles => v1::Operation::SecurityProfiles,
        Operation::FinancialStatements => v1::Operation::FinancialStatements,
        Operation::MarketStatistics => v1::Operation::MarketStatistics,
        Operation::TechnicalBars => v1::Operation::TechnicalBars,
        Operation::CorporateActions => v1::Operation::CorporateActions,
        Operation::BoardDirectory => v1::Operation::BoardDirectory,
        Operation::BoardConstituents => v1::Operation::BoardConstituents,
        Operation::BoardMemberships => v1::Operation::BoardMemberships,
        Operation::ResearchReports => v1::Operation::ResearchReports,
        Operation::ResearchDocuments => v1::Operation::ResearchDocuments,
        Operation::Consensus => v1::Operation::Consensus,
        Operation::TargetPrices => v1::Operation::TargetPrices,
        Operation::SemanticSearch => v1::Operation::SemanticSearch,
        Operation::FundFlowSeries => v1::Operation::FundFlowSeries,
        Operation::BoardFlows => v1::Operation::BoardFlows,
        Operation::MarginData => v1::Operation::MarginData,
        Operation::BlockTrades => v1::Operation::BlockTrades,
        Operation::HolderCounts => v1::Operation::HolderCounts,
        Operation::LockupEvents => v1::Operation::LockupEvents,
        Operation::DividendPlans => v1::Operation::DividendPlans,
        Operation::PostCloseFlows => v1::Operation::PostCloseFlows,
        Operation::NorthboundDaily => v1::Operation::NorthboundDaily,
        Operation::LimitPools => v1::Operation::LimitPools,
        Operation::StrongStockReasons => v1::Operation::StrongStockReasons,
        Operation::DragonTiger => v1::Operation::DragonTiger,
        Operation::MarketDragonTiger => v1::Operation::MarketDragonTiger,
        Operation::DragonTigerDiscovery => v1::Operation::DragonTigerDiscovery,
        Operation::MarketRankings => v1::Operation::MarketRankings,
        Operation::MarketBreadth => v1::Operation::MarketBreadth,
        Operation::Popularity => v1::Operation::Popularity,
        Operation::ConceptHits => v1::Operation::ConceptHits,
        Operation::OptionData => v1::Operation::OptionData,
        Operation::ProviderTopNRankings => v1::Operation::ProviderTopNRankings,
        Operation::InstrumentNews => v1::Operation::InstrumentNews,
        Operation::IndexQuotes => v1::Operation::IndexQuotes,
        Operation::IntradayShape => v1::Operation::IntradayShape,
        Operation::T0Evidence => v1::Operation::T0Evidence,
        Operation::OutcomeDailyBars => v1::Operation::OutcomeDailyBars,
        Operation::UpperLimitPoolReview => v1::Operation::UpperLimitPoolReview,
        Operation::CurrentAuctionObservations => v1::Operation::CurrentAuctionObservations,
        Operation::EconomicReleaseObservations => v1::Operation::EconomicReleaseObservations,
        Operation::EconomicReleaseSchedule => v1::Operation::EconomicReleaseSchedule,
        Operation::OfficialPublications => v1::Operation::OfficialPublications,
        Operation::OfficialPublication => v1::Operation::OfficialPublication,
        Operation::TradingCalendar => v1::Operation::TradingCalendar,
        Operation::QualifiedTradingFacts => v1::Operation::QualifiedTradingFacts,
        Operation::InstitutionalHoldings => v1::Operation::InstitutionalHoldings,
    }
}

/// Records one bounded server-side failure for operators.
///
/// The record carries a stable event identity, the request ID, the operation and
/// the reason code, and deliberately never the failure message. Several of the
/// arms that call this hand the caller a scrubbed or Provider-derived message, so
/// the caller cannot reconstruct what happened from the response alone, and until
/// this record existed such a request could leave no server-side trace at all.
///
/// `stage` is the field name `provider_failure` and `provider_route_failure` already
/// use for their reason code, so every server-side refusal greps as one vocabulary.
fn log_service_failure(request_id: &str, operation: Operation, reason_code: &str) {
    logging::event(
        Level::Error,
        "grpc_server",
        "service_failure",
        format_args!(
            "{}",
            service_failure_record(request_id, operation, reason_code)
        ),
    );
}

/// The exact body of a `service_failure` record.
///
/// Split from `log_service_failure` so the bounded shape is directly testable:
/// `logging::event` writes to the process stderr and has no injectable sink.
fn service_failure_record(request_id: &str, operation: Operation, reason_code: &str) -> String {
    format!(
        "stage={} request_id={:?} operation={}",
        reason_code,
        safe_log_value(request_id, 128),
        operation.as_str(),
    )
}

/// Records one seam-level `query_failure` for a refusal that carries an
/// encoded [`v1::ErrorDetail`].
///
/// This is deliberately independent of the per-arm records: it reads the same
/// trailer the caller receives, so the reason code always matches what the
/// client sees, and it runs in the async wrapper every RPC shares. The record
/// carries only closed vocabulary (gRPC code, reason code, operation, Provider
/// name); the failure message never enters it (BR-057).
fn log_query_failure(request_id: &str, operation: Operation, status: &Status) {
    let (reason_code, provider) = status
        .metadata()
        .get_bin(ERROR_DETAIL_METADATA_KEY)
        .and_then(|value| value.to_bytes().ok())
        .and_then(|bytes| v1::ErrorDetail::decode(bytes.as_ref()).ok())
        .map(|detail| (detail.reason_code, detail.provider))
        .unwrap_or_default();
    logging::event(
        Level::Error,
        "grpc_server",
        "query_failure",
        format_args!(
            "{}",
            query_failure_record(
                request_id,
                operation,
                &reason_code,
                status.code(),
                &provider
            )
        ),
    );
}

/// The exact body of a `query_failure` record.
///
/// Split from [`log_query_failure`] so the bounded shape is directly testable.
fn query_failure_record(
    request_id: &str,
    operation: Operation,
    reason_code: &str,
    code: Code,
    provider: &str,
) -> String {
    format!(
        "stage={} request_id={:?} operation={} code={:?} provider={:?}",
        safe_log_value(reason_code, 64),
        safe_log_value(request_id, 128),
        operation.as_str(),
        code,
        safe_log_value(provider, 64),
    )
}

/// Connect-class TDX hq failure signatures as they surface at the service
/// boundary. `map_tdx_error` routes Io/Connection/ConnectionTimeout/
/// SetupFailed/Disconnected/RetryExhausted into `ServiceError::Unavailable`
/// with the TdxError display text, so these prefixes are stable. Deliberately
/// narrow: a transport word inside another provider reason does not count.
fn tdx_hq_connect_reason(error: &ServiceError) -> Option<&str> {
    let ServiceError::Unavailable { reason, .. } = error else {
        return None;
    };
    const SIGNATURES: [&str; 5] = [
        "Connection error:",
        "Connection timeout",
        "Setup handshake failed:",
        "Server disconnected",
        "Retry exhausted after",
    ];
    if SIGNATURES
        .iter()
        .any(|signature| reason.contains(signature))
    {
        Some(reason.as_str())
    } else {
        None
    }
}

fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn status_from_error(request_id: &str, operation: Operation, error: ServiceError) -> Status {
    // A single-provider no-price list rides the same error as the
    // human-readable reason. Routed failures leave this field empty and carry
    // each arm's list on its own attempt instead.
    let instruments = match &error {
        ServiceError::ProviderFailure { instruments, .. } => instruments.clone(),
        _ => Vec::new(),
    };
    let (
        code,
        reason_code,
        retryable,
        message,
        provider,
        evidence_code,
        evidence_field,
        record_index,
        provider_attempts,
    ) = match error {
        ServiceError::InvalidRequest(message) => (
            Code::InvalidArgument,
            "invalid_request",
            false,
            message,
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::Unsupported { reason, .. } => (
            Code::Unimplemented,
            "capability_unadmitted",
            false,
            reason,
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::Unauthenticated => (
            Code::Unauthenticated,
            "unauthenticated",
            false,
            "authentication failed".to_owned(),
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::PermissionDenied(message) => (
            Code::PermissionDenied,
            "permission_denied",
            false,
            message,
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::ResourceExhausted(message) => (
            Code::ResourceExhausted,
            "resource_exhausted",
            true,
            message,
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::DeadlineExceeded(message) => (
            Code::DeadlineExceeded,
            "deadline_exceeded",
            true,
            message,
            String::new(),
            String::new(),
            String::new(),
            None,
            Vec::new(),
        ),
        ServiceError::Unavailable { reason, .. } => {
            // `provider_unavailable` is the one reason code two arms produce, and
            // only the other one (`ProviderFailure { kind: Unavailable }`) recorded
            // it. A Provider transport outage therefore reached the caller as a
            // retryable `UNAVAILABLE` while leaving the operator nothing: measured
            // on 2026-09-22, a three-hour Eastmoney outage affecting four
            // operations wrote zero records.
            log_service_failure(request_id, operation, "provider_unavailable");
            (
                Code::Unavailable,
                "provider_unavailable",
                true,
                reason,
                String::new(),
                String::new(),
                String::new(),
                None,
                Vec::new(),
            )
        }
        ServiceError::ProviderFailure {
            operation: rejected_operation,
            provider,
            kind,
            provider_reason,
            ..
        } => {
            let (code, reason_code, retryable, message) = match kind {
                ProviderFailureKind::AuthenticationRejected => (
                    Code::PermissionDenied,
                    "provider_authentication_rejected",
                    false,
                    "provider authentication rejected",
                ),
                ProviderFailureKind::RateLimited => (
                    Code::ResourceExhausted,
                    "provider_rate_limited",
                    true,
                    "provider rate limited the query",
                ),
                ProviderFailureKind::QueryRejected => (
                    Code::FailedPrecondition,
                    "external_query_rejected",
                    false,
                    "provider rejected external query",
                ),
                ProviderFailureKind::ResponseInvalid => (
                    Code::FailedPrecondition,
                    "provider_response_invalid",
                    false,
                    "provider response violated its contract",
                ),
                ProviderFailureKind::Unavailable => (
                    Code::Unavailable,
                    "provider_unavailable",
                    true,
                    "provider is unavailable",
                ),
                ProviderFailureKind::NoLastTradedPrice => (
                    Code::FailedPrecondition,
                    "no_last_traded_price",
                    false,
                    "no last-traded price for one or more instruments",
                ),
            };
            logging::event(
                Level::Error,
                "grpc_server",
                "provider_failure",
                format_args!(
                    "stage={} request_id={:?} operation={} provider={:?} provider_reason={:?}",
                    reason_code,
                    safe_log_value(request_id, 128),
                    rejected_operation.as_str(),
                    safe_log_value(&provider, 64),
                    safe_log_value(&provider_reason, 512),
                ),
            );
            // The caller needs the instrument list, not just a boolean state.
            let message = if matches!(kind, ProviderFailureKind::NoLastTradedPrice) {
                format!("{message}: {provider_reason}")
            } else {
                message.to_owned()
            };
            (
                code,
                reason_code,
                retryable,
                message,
                provider,
                String::new(),
                String::new(),
                None,
                Vec::new(),
            )
        }
        ServiceError::ProviderRouteFailure {
            operation: routed_operation,
            exhausted,
            attempts,
            ..
        } => {
            let retryable = !attempts.is_empty() && attempts.iter().all(ProviderAttempt::retryable);
            let provider = attempts
                .last()
                .map(|attempt| attempt.provider().to_owned())
                .unwrap_or_default();
            let reason_code = if exhausted {
                "provider_route_exhausted"
            } else {
                "provider_route_stopped"
            };
            // The attempt trace is otherwise reachable only by decoding the
            // magic-error-detail-bin trailer, which leaves an operator unable to
            // tell which candidate stopped the route.
            let attempt_trace = attempts
                .iter()
                .map(|attempt| format!("{}:{}", attempt.provider(), attempt.reason_code()))
                .collect::<Vec<_>>()
                .join(",");
            logging::event(
                Level::Error,
                "grpc_server",
                "provider_route_failure",
                format_args!(
                    "stage={} request_id={:?} operation={} attempt_count={} attempts={}",
                    reason_code,
                    safe_log_value(request_id, 128),
                    routed_operation.as_str(),
                    attempts.len(),
                    safe_log_value(&attempt_trace, 512),
                ),
            );
            (
                if retryable {
                    Code::Unavailable
                } else {
                    Code::FailedPrecondition
                },
                reason_code,
                retryable,
                "provider route did not produce an admitted batch".to_owned(),
                provider,
                String::new(),
                String::new(),
                None,
                attempts,
            )
        }
        ServiceError::ReportNotPublished(message) => {
            log_service_failure(request_id, operation, "report_not_published");
            (
                Code::FailedPrecondition,
                "report_not_published",
                true,
                message,
                String::new(),
                String::new(),
                String::new(),
                None,
                Vec::new(),
            )
        }
        ServiceError::FailedPrecondition(message) => {
            log_service_failure(request_id, operation, "source_precondition_failed");
            (
                Code::FailedPrecondition,
                "source_precondition_failed",
                false,
                message,
                String::new(),
                String::new(),
                String::new(),
                None,
                Vec::new(),
            )
        }
        ServiceError::InvalidEvidence {
            provider,
            evidence_code,
            evidence_field,
            record_index,
            message,
        } => {
            log_service_failure(request_id, operation, "invalid_evidence");
            (
                Code::FailedPrecondition,
                "invalid_evidence",
                false,
                message,
                provider,
                evidence_code,
                evidence_field,
                record_index,
                Vec::new(),
            )
        }
        ServiceError::Internal(_) => {
            // The caller receives a scrubbed message, so this record is the only
            // place the failure is visible at all. The message itself stays out of
            // the log: it is not repository-authored text (BR-057).
            log_service_failure(request_id, operation, "internal");
            (
                Code::Internal,
                "internal",
                false,
                "internal service error".to_owned(),
                String::new(),
                String::new(),
                String::new(),
                None,
                Vec::new(),
            )
        }
    };
    if provider_attempts.len() > MAX_PROVIDER_ATTEMPTS {
        logging::event(
            Level::Error,
            "grpc_server",
            "provider_attempt_limit_exceeded",
            format_args!(
                "request_id={:?} operation={} attempt_count={} maximum={}",
                safe_log_value(request_id, 128),
                operation.as_str(),
                provider_attempts.len(),
                MAX_PROVIDER_ATTEMPTS,
            ),
        );
        let detail = v1::ErrorDetail {
            request_id: request_id.to_owned(),
            operation: grpc_operation(operation) as i32,
            provider: String::new(),
            reason_code: "internal".to_owned(),
            retryable: false,
            admission: v1::AdmissionState::Unadmitted as i32,
            evidence_code: String::new(),
            evidence_field: String::new(),
            record_index: 0,
            has_record_index: false,
            provider_attempts: Vec::new(),
            instruments: Vec::new(),
        }
        .encode_to_vec();
        let mut metadata = MetadataMap::new();
        metadata.insert_bin(
            ERROR_DETAIL_METADATA_KEY,
            MetadataValue::from_bytes(&detail),
        );
        return Status::with_metadata(Code::Internal, "internal service error", metadata);
    }
    let detail = v1::ErrorDetail {
        request_id: request_id.to_owned(),
        operation: grpc_operation(operation) as i32,
        provider,
        reason_code: reason_code.to_owned(),
        retryable,
        admission: v1::AdmissionState::Unadmitted as i32,
        evidence_code,
        evidence_field,
        record_index: record_index.unwrap_or_default(),
        has_record_index: record_index.is_some(),
        instruments,
        provider_attempts: provider_attempts
            .into_iter()
            .enumerate()
            .map(|(index, attempt)| v1::ProviderAttemptDetail {
                ordinal: u32::try_from(index + 1).unwrap_or(u32::MAX),
                provider: attempt.provider().to_owned(),
                outcome: attempt.outcome().to_owned(),
                reason_code: attempt.reason_code().to_owned(),
                retryable: attempt.retryable(),
                terminal: attempt.terminal(),
                instruments: attempt.instruments().to_vec(),
            })
            .collect(),
    }
    .encode_to_vec();
    let mut metadata = MetadataMap::new();
    metadata.insert_bin(
        ERROR_DETAIL_METADATA_KEY,
        MetadataValue::from_bytes(&detail),
    );
    Status::with_metadata(code, message, metadata)
}

fn safe_log_value(value: &str, maximum_chars: usize) -> String {
    let value = value
        .chars()
        .filter(|character| !character.is_control())
        .take(maximum_chars)
        .collect::<String>();
    if value.is_empty() {
        "<empty>".to_owned()
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use magic_market_grpc_contracts::v1::market_data_service_server::MarketDataService;
    use magic_market_grpc_contracts::v1::system_service_server::SystemService;
    use magic_market_service::{Capability, OperationRegistry, ProviderAttempt, QueryResult};

    use super::*;

    async fn official_wire_client(
        registry: OperationRegistry,
    ) -> (
        v1::market_data_service_client::MarketDataServiceClient<tonic::transport::Channel>,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<Result<(), tonic::transport::Error>>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let application = GrpcApplication::new(
            Arc::new(registry),
            2 * 1024 * 1024,
            2,
            2,
            Duration::from_secs(30),
            None,
        )
        .unwrap();
        let (shutdown, stop) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(
                    v1::market_data_service_server::MarketDataServiceServer::new(application),
                )
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stop.await;
                    },
                ),
        );
        let client = v1::market_data_service_client::MarketDataServiceClient::connect(format!(
            "http://{address}"
        ))
        .await
        .unwrap();
        (client, shutdown, task)
    }

    fn official_request(
        provider: &str,
        schema: &str,
        value: serde_json::Value,
    ) -> v1::QueryRequest {
        v1::QueryRequest {
            context: Some(v1::RequestContext {
                protocol_version: PROTOCOL_VERSION,
                request_id: "official-wire-fixture".into(),
            }),
            preferred_provider: provider.into(),
            payload: Some(v1::CanonicalPayload {
                schema: schema.into(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.into(),
                data: serde_json::to_vec(&value).unwrap(),
            }),
            allow_unadmitted: false,
        }
    }

    #[tokio::test]
    async fn official_rpc_methods_preserve_date_only_payloads_over_real_grpc() {
        use magic_market_composition::{
            OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA, OFFICIAL_PUBLICATION_LISTING_SCHEMA,
            OFFICIAL_PUBLICATION_REQUEST_SCHEMA, OFFICIAL_PUBLICATION_SCHEMA,
        };
        let mut registry = OperationRegistry::all_unadmitted("fixture unavailable");
        for (operation, request_schema, record_schema) in [
            (
                Operation::OfficialPublications,
                OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA,
                OFFICIAL_PUBLICATION_LISTING_SCHEMA,
            ),
            (
                Operation::OfficialPublication,
                OFFICIAL_PUBLICATION_REQUEST_SCHEMA,
                OFFICIAL_PUBLICATION_SCHEMA,
            ),
        ] {
            registry.register_handler(Capability {operation, repository_admitted:true, runtime_available:true,
                provider:"Mof".into(), exact_scope:"fixture date-only official response".into(), blocker:None, diagnostic_available:false},
                move |command| {
                    assert_eq!(command.operation(), operation);
                    assert_eq!(command.payload().schema(), request_schema);
                    Ok(QueryResult {provider:"Mof".into(), batch_id:"fixture-official-evidence".into(), complete:true,
                        observed_at:"2026-10-01T01:00:00Z".into(), source_at:None,
                        records:vec![CanonicalPayload::new(record_schema, 1,
                            br#"{"source":"Mof","precision":"Date","publication_label":"2026-09-30"}"#.to_vec(),4096)?],
                        repository_admitted:true, diagnostic_blocker:None})
                }).unwrap();
        }
        let (mut client, shutdown, task) = official_wire_client(registry).await;
        let list = client
            .official_publications(official_request(
                "Mof",
                OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA,
                serde_json::json!({"limit":1}),
            ))
            .await
            .unwrap()
            .into_inner();
        let article = client
            .official_publication(official_request(
                "Mof",
                OFFICIAL_PUBLICATION_REQUEST_SCHEMA,
                serde_json::json!({"url":"https://fixture.example.test/original"}),
            ))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(list.operation, 64);
        assert_eq!(article.operation, 65);
        for response in [list, article] {
            assert_eq!(response.selected_provider, "Mof");
            assert!(response.source_at.is_empty());
            assert_eq!(response.admission, v1::AdmissionState::Admitted as i32);
            let value: serde_json::Value =
                serde_json::from_slice(&response.records[0].data).unwrap();
            assert_eq!(value["precision"], "Date");
            assert_eq!(value["publication_label"], "2026-09-30");
        }
        shutdown.send(()).unwrap();
        task.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "bounded live probe of eight public official sources over gRPC"]
    async fn official_publications_live_grpc_probe() {
        use magic_market_composition::{
            official_publication_registry, OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA,
            OFFICIAL_PUBLICATION_REQUEST_SCHEMA,
        };
        let registry = tokio::task::spawn_blocking(|| {
            official_publication_registry(Duration::from_secs(15), 2 * 1024 * 1024).unwrap()
        })
        .await
        .unwrap();
        let (mut client, shutdown, task) = official_wire_client(registry).await;
        let mut failures = Vec::new();
        for round in 1..=2 {
            for provider in ["Nbs", "Pbc", "Ndrc", "Mof", "Miit", "Mofcom", "Nea", "Csrc"] {
                let list = client
                    .official_publications(official_request(
                        provider,
                        OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA,
                        serde_json::json!({"limit":1}),
                    ))
                    .await;
                let list = match list {
                    Ok(response) => response.into_inner(),
                    Err(error) => {
                        failures.push(format!("round={round} {provider} listing: {error}"));
                        continue;
                    }
                };
                assert_eq!(list.operation, 64);
                assert_eq!(list.selected_provider, provider);
                assert!(list.complete && list.source_at.is_empty());
                assert_eq!(list.admission, v1::AdmissionState::Admitted as i32);
                let value: serde_json::Value =
                    serde_json::from_slice(&list.records[0].data).unwrap();
                assert_eq!(value["source"], provider);
                assert_eq!(value["response_sha256"].as_str().unwrap().len(), 64);
                let url = value["items"][0]["canonical_url"].as_str().unwrap();
                let article = client
                    .official_publication(official_request(
                        provider,
                        OFFICIAL_PUBLICATION_REQUEST_SCHEMA,
                        serde_json::json!({"url":url}),
                    ))
                    .await;
                let article = match article {
                    Ok(response) => response.into_inner(),
                    Err(error) => {
                        failures.push(format!("round={round} {provider} original: {error}"));
                        continue;
                    }
                };
                assert_eq!(article.operation, 65);
                assert_eq!(article.selected_provider, provider);
                assert!(article.complete && article.source_at.is_empty());
                assert_eq!(article.admission, v1::AdmissionState::Admitted as i32);
                let original: serde_json::Value =
                    serde_json::from_slice(&article.records[0].data).unwrap();
                assert_eq!(original["canonical_url"], url);
                assert!(!original["content"].as_str().unwrap().trim().is_empty());
                println!(
                    "{}",
                    serde_json::json!({"round":round,"provider":provider,"url":url,
                    "list_batch_id":list.batch_id,"article_batch_id":article.batch_id,
                    "list_response_sha256":value["response_sha256"],"article_response_sha256":original["response_sha256"],
                    "observed_at":original["observed_at"],"precision":original["precision"],
                    "publication_label":original["publication_label"],"origin":original["publication_label_origin"]})
                );
            }
        }
        let mut blocked = official_request(
            "Gacc",
            OFFICIAL_PUBLICATIONS_REQUEST_SCHEMA,
            serde_json::json!({"limit":1}),
        );
        blocked.allow_unadmitted = true;
        assert_eq!(
            client
                .official_publications(blocked)
                .await
                .unwrap_err()
                .code(),
            Code::Unimplemented
        );
        shutdown.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    struct SlowGateway {
        delay: Duration,
    }

    impl BlockingQueryGateway for SlowGateway {
        fn capabilities(&self) -> Vec<Capability> {
            Vec::new()
        }

        fn execute(&self, _command: QueryCommand) -> Result<QueryResult, ServiceError> {
            std::thread::sleep(self.delay);
            Err(ServiceError::Unavailable {
                operation: Operation::RealtimeQuotes,
                reason: "slow test provider".to_owned(),
            })
        }
    }

    fn request() -> Request<v1::QueryRequest> {
        Request::new(v1::QueryRequest {
            context: Some(v1::RequestContext {
                protocol_version: PROTOCOL_VERSION,
                request_id: "request-1".to_owned(),
            }),
            preferred_provider: String::new(),
            payload: Some(v1::CanonicalPayload {
                schema: "test.request".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data: b"{}".to_vec(),
            }),
            allow_unadmitted: false,
        })
    }

    #[test]
    fn tdx_pool_covers_the_slow_tdx_families_only() {
        for operation in [
            Operation::BoardDirectory,
            Operation::BoardConstituents,
            Operation::ConceptHits,
            Operation::SecurityProfiles,
        ] {
            assert!(operation_uses_tdx_pool(operation));
        }
        for operation in [
            Operation::RealtimeQuotes,
            Operation::HistoricalBars,
            Operation::GlobalNews,
            Operation::BoardMemberships,
        ] {
            assert!(!operation_uses_tdx_pool(operation));
        }
    }

    #[test]
    fn tdx_hq_connect_signature_detection_is_narrow() {
        fn unavailable(reason: &str) -> ServiceError {
            ServiceError::Unavailable {
                operation: Operation::RealtimeQuotes,
                reason: reason.to_owned(),
            }
        }
        for signature in [
            "Connection error: all servers unreachable",
            "Connection timeout",
            "Setup handshake failed: login rejected",
            "Server disconnected",
            "Retry exhausted after 3 attempts",
        ] {
            assert!(
                tdx_hq_connect_reason(&unavailable(signature)).is_some(),
                "signature must match: {signature}"
            );
        }
        assert!(tdx_hq_connect_reason(&unavailable("slow test provider")).is_none());
        assert!(tdx_hq_connect_reason(&ServiceError::FailedPrecondition(
            "Connection error: not a transport failure".to_owned()
        ))
        .is_none());
    }

    fn hq_test_app() -> GrpcApplication<OperationRegistry> {
        GrpcApplication::new(
            Arc::new(OperationRegistry::all_unadmitted("hq test")),
            1024,
            1,
            1,
            Duration::from_secs(1),
            None,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn hq_health_degrades_at_threshold_and_recovers_on_tdx_success() {
        let application = hq_test_app();
        let failure = ServiceError::Unavailable {
            operation: Operation::RealtimeQuotes,
            reason: "Connection error: all servers unreachable".to_owned(),
        };
        application.note_hq_connect_failure(&failure).await;
        application.note_hq_connect_failure(&failure).await;
        assert!(!application.lock_hq_health().degraded);
        application.note_hq_connect_failure(&failure).await;
        {
            let health = application.lock_hq_health();
            assert!(health.degraded);
            assert_eq!(health.consecutive_failures, 3);
            assert!(health.last_degraded_emit.is_some());
        }
        // Non-TDX failures neither count nor reset the streak.
        application
            .note_hq_connect_failure(&ServiceError::Unavailable {
                operation: Operation::RealtimeQuotes,
                reason: "slow test provider".to_owned(),
            })
            .await;
        assert_eq!(application.lock_hq_health().consecutive_failures, 3);
        // A success from a non-TDX provider is not a recovery signal.
        application.note_hq_served("Eastmoney").await;
        assert!(application.lock_hq_health().degraded);
        // The first TDX-served success recovers and resets the streak.
        application.note_hq_served("Tdx").await;
        let health = application.lock_hq_health();
        assert!(!health.degraded);
        assert_eq!(health.consecutive_failures, 0);
        assert!(health.degraded_since.is_none());
    }

    #[tokio::test]
    async fn hq_health_re_degradation_inside_cooldown_is_suppressed() {
        let application = hq_test_app();
        let failure = ServiceError::Unavailable {
            operation: Operation::RealtimeQuotes,
            reason: "Connection timeout".to_owned(),
        };
        for _ in 0..3 {
            application.note_hq_connect_failure(&failure).await;
        }
        let first_emit = application.lock_hq_health().last_degraded_emit;
        assert!(first_emit.is_some());
        application.note_hq_served("Tdx").await;
        for _ in 0..3 {
            application.note_hq_connect_failure(&failure).await;
        }
        let health = application.lock_hq_health();
        assert!(health.degraded);
        assert_eq!(health.last_degraded_emit, first_emit);
    }

    #[test]
    fn invalid_evidence_status_has_safe_non_retryable_structured_details() {
        let status = status_from_error(
            "request-evidence",
            Operation::Consensus,
            ServiceError::InvalidEvidence {
                provider: "Tonghuashun".to_owned(),
                evidence_code: "consensus_numeric_order".to_owned(),
                evidence_field: "consensus.mean".to_owned(),
                record_index: Some(2),
                message: "consensus evidence is inconsistent".to_owned(),
            },
        );
        assert_eq!(status.code(), Code::FailedPrecondition);
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "invalid_evidence");
        assert!(!detail.retryable);
        assert_eq!(detail.admission, v1::AdmissionState::Unadmitted as i32);
        assert_eq!(detail.provider, "Tonghuashun");
        assert_eq!(detail.evidence_code, "consensus_numeric_order");
        assert_eq!(detail.evidence_field, "consensus.mean");
        assert_eq!(detail.record_index, 2);
        assert!(detail.has_record_index);
        assert!(detail.instruments.is_empty());
    }

    #[test]
    fn no_last_traded_price_message_carries_the_instrument_list() {
        let status = status_from_error(
            "request-quote-untraded",
            Operation::RealtimeQuotes,
            ServiceError::ProviderFailure {
                operation: Operation::RealtimeQuotes,
                provider: "Sina".to_owned(),
                kind: ProviderFailureKind::NoLastTradedPrice,
                provider_reason: "2 instrument(s): 600396,603915".to_owned(),
                instruments: vec!["600396".to_owned(), "603915".to_owned()],
            },
        );
        assert_eq!(status.code(), Code::FailedPrecondition);
        assert_eq!(
            status.message(),
            "no last-traded price for one or more instruments: 2 instrument(s): 600396,603915"
        );
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "no_last_traded_price");
        assert_eq!(detail.instruments, ["600396", "603915"]);
        assert!(!detail.retryable);
        assert_eq!(detail.provider, "Sina");
    }

    #[test]
    fn provider_route_failure_leaves_top_level_instruments_empty() {
        let status = status_from_error(
            "request-quote-route",
            Operation::RealtimeQuotes,
            ServiceError::ProviderRouteFailure {
                operation: Operation::RealtimeQuotes,
                exhausted: true,
                attempts: vec![
                    ProviderAttempt::new("Sina".to_owned(), "failed", "no_data", false, false)
                        .unwrap(),
                    ProviderAttempt::new("Tencent".to_owned(), "failed", "transport", true, false)
                        .unwrap(),
                ],
            },
        );
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "provider_route_exhausted");
        assert!(detail.instruments.is_empty());
        assert!(detail
            .provider_attempts
            .iter()
            .all(|attempt| attempt.instruments.is_empty()));
    }

    #[test]
    fn route_failure_reports_no_price_instruments_per_provider() {
        fn capability(provider: &str) -> Capability {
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
        fn no_price(provider: &str, code: &str) -> ServiceError {
            ServiceError::ProviderFailure {
                operation: Operation::RealtimeQuotes,
                provider: provider.to_owned(),
                kind: ProviderFailureKind::NoLastTradedPrice,
                provider_reason: "no last-traded price".to_owned(),
                instruments: vec![code.to_owned()],
            }
        }

        let payload =
            CanonicalPayload::new("test.request", 1, br#"{"value":1}"#.to_vec(), 1024).unwrap();
        let mut registry = OperationRegistry::all_unadmitted("missing");
        registry
            .register_handler(capability("Sina"), |_| Err(no_price("Sina", "600519")))
            .unwrap();
        registry
            .register_handler(capability("Tencent"), |_| {
                Err(no_price("Tencent", "000016"))
            })
            .unwrap();
        let error = registry
            .execute(
                QueryCommand::new("route-no-price", Operation::RealtimeQuotes, None, payload)
                    .unwrap(),
            )
            .unwrap_err();

        let status = status_from_error("route-no-price", Operation::RealtimeQuotes, error);
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "provider_route_exhausted");
        assert!(detail.instruments.is_empty());
        assert_eq!(detail.provider_attempts.len(), 2);
        assert_eq!(
            detail.provider_attempts[0].instruments,
            vec!["600519".to_owned()]
        );
        assert_eq!(
            detail.provider_attempts[1].instruments,
            vec!["000016".to_owned()]
        );
    }

    #[test]
    fn external_query_rejection_is_safe_structured_and_non_retryable() {
        let status = status_from_error(
            "request-cls-rejected",
            Operation::GlobalNews,
            ServiceError::ProviderFailure {
                operation: Operation::GlobalNews,
                provider: "Cailianpress".to_owned(),
                kind: ProviderFailureKind::QueryRejected,
                provider_reason: "errno=1001 message=bad sign".to_owned(),
                instruments: Vec::new(),
            },
        );
        assert_eq!(status.code(), Code::FailedPrecondition);
        assert_eq!(status.message(), "provider rejected external query");
        assert!(!status.message().contains("bad sign"));
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "external_query_rejected");
        assert!(!detail.retryable);
        assert_eq!(detail.admission, v1::AdmissionState::Unadmitted as i32);
        assert_eq!(detail.provider, "Cailianpress");
        assert!(detail.evidence_code.is_empty());
        assert!(detail.evidence_field.is_empty());
        assert!(!detail.has_record_index);
        assert_eq!(safe_log_value("bad\r\nsign", 32), "badsign");
        assert_eq!(safe_log_value("123456", 4), "1234");
    }

    #[test]
    fn routed_failure_preserves_every_safe_typed_provider_attempt() {
        let status = status_from_error(
            "request-route-attempts",
            Operation::IndexQuotes,
            ServiceError::ProviderRouteFailure {
                operation: Operation::IndexQuotes,
                exhausted: true,
                attempts: vec![
                    ProviderAttempt::new("Tencent", "failed", "transport", true, false).unwrap(),
                    ProviderAttempt::new("Tdx", "rejected", "evidence", false, false).unwrap(),
                ],
            },
        );
        assert_eq!(status.code(), Code::FailedPrecondition);
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "provider_route_exhausted");
        assert!(!detail.retryable);
        assert_eq!(detail.provider_attempts.len(), 2);
        assert_eq!(detail.provider_attempts[0].ordinal, 1);
        assert_eq!(detail.provider_attempts[0].provider, "Tencent");
        assert_eq!(detail.provider_attempts[0].outcome, "failed");
        assert_eq!(detail.provider_attempts[0].reason_code, "transport");
        assert!(detail.provider_attempts[0].retryable);
        assert_eq!(detail.provider_attempts[1].ordinal, 2);
        assert_eq!(detail.provider_attempts[1].provider, "Tdx");
        assert_eq!(detail.provider_attempts[1].outcome, "rejected");
        assert_eq!(detail.provider_attempts[1].reason_code, "evidence");
        assert!(!detail.provider_attempts[1].retryable);
    }

    #[test]
    fn routed_failure_rejects_attempt_overflow_instead_of_truncating() {
        let attempts = (0..17)
            .map(|index| {
                ProviderAttempt::new(
                    format!("Provider{index}"),
                    "failed",
                    "transport",
                    true,
                    false,
                )
                .unwrap()
            })
            .collect();
        let status = status_from_error(
            "request-route-overflow",
            Operation::RealtimeQuotes,
            ServiceError::ProviderRouteFailure {
                operation: Operation::RealtimeQuotes,
                exhausted: true,
                attempts,
            },
        );

        assert_eq!(status.code(), Code::Internal);
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "internal");
        assert!(!detail.retryable);
        assert!(detail.provider_attempts.is_empty());
    }

    #[test]
    fn provider_failure_kinds_have_closed_safe_status_contracts() {
        let cases = [
            (
                ProviderFailureKind::AuthenticationRejected,
                Code::PermissionDenied,
                "provider_authentication_rejected",
                false,
            ),
            (
                ProviderFailureKind::RateLimited,
                Code::ResourceExhausted,
                "provider_rate_limited",
                true,
            ),
            (
                ProviderFailureKind::QueryRejected,
                Code::FailedPrecondition,
                "external_query_rejected",
                false,
            ),
            (
                ProviderFailureKind::ResponseInvalid,
                Code::FailedPrecondition,
                "provider_response_invalid",
                false,
            ),
            (
                ProviderFailureKind::Unavailable,
                Code::Unavailable,
                "provider_unavailable",
                true,
            ),
        ];
        for (kind, expected_code, expected_reason, expected_retryable) in cases {
            let status = status_from_error(
                "request-provider-failure",
                Operation::GlobalNews,
                ServiceError::ProviderFailure {
                    operation: Operation::GlobalNews,
                    provider: "Cailianpress".to_owned(),
                    kind,
                    provider_reason: "internal-only reason".to_owned(),
                    instruments: Vec::new(),
                },
            );
            assert_eq!(status.code(), expected_code);
            assert!(!status.message().contains("internal-only"));
            let detail = v1::ErrorDetail::decode(
                status
                    .metadata()
                    .get_bin(ERROR_DETAIL_METADATA_KEY)
                    .unwrap()
                    .to_bytes()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(detail.reason_code, expected_reason);
            assert_eq!(detail.retryable, expected_retryable);
            assert_eq!(detail.provider, "Cailianpress");
        }
    }

    #[tokio::test]
    async fn degraded_t0_evidence_response_publishes_degradation_event() {
        let mut registry = OperationRegistry::all_unadmitted("fixture registry");
        registry
            .register_handler(
                Capability {
                    operation: Operation::T0Evidence,
                    repository_admitted: true,
                    runtime_available: true,
                    provider: "Tdx".to_owned(),
                    exact_scope: "fixture degraded T0 bundle".to_owned(),
                    blocker: None,
                    diagnostic_available: false,
                },
                move |_command| {
                    Ok(QueryResult {
                        provider: "Tdx".to_owned(),
                        batch_id: "fixture-t0-batch".to_owned(),
                        complete: false,
                        observed_at: "2026-10-14T15:35:00+08:00".to_owned(),
                        source_at: None,
                        records: Vec::new(),
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        let hub = EventHub::new(2, 8, 8, 32_768, 4096, 4, Duration::from_millis(40)).unwrap();
        let application = GrpcApplication::new(
            Arc::new(registry),
            2 * 1024 * 1024,
            2,
            2,
            Duration::from_secs(30),
            Some(Arc::new(hub.clone())),
        )
        .unwrap();
        let body = serde_json::json!({
            "instruments": [{"exchange": "Shanghai", "code": "600519", "asset_class": "Equity"}],
            "daily_bar_count": 1,
            "five_minute_bar_count": 1,
            "requested_at": "2026-10-14T15:30:00+08:00"
        });
        let mut request = request();
        request.get_mut().payload = Some(v1::CanonicalPayload {
            schema: "magic.market.t0_evidence.request".to_owned(),
            schema_version: 2,
            content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
            data: serde_json::to_vec(&body).unwrap(),
        });
        let response = application
            .query_inner(Operation::T0Evidence, request)
            .await
            .unwrap()
            .into_inner();
        assert!(!response.complete);
        assert_eq!(response.batch_id, "fixture-t0-batch");
        let telemetry = hub.listener_status("t0-degraded-status".to_owned()).await;
        assert_eq!(telemetry.events_published_total, 1);
    }

    #[tokio::test]
    async fn unadmitted_rpc_fails_before_io_with_structured_details() {
        let application = GrpcApplication::new(
            Arc::new(OperationRegistry::all_unadmitted("evidence missing")),
            1024,
            1,
            1,
            Duration::from_secs(1),
            None,
        )
        .unwrap();
        let status = application.realtime_quotes(request()).await.unwrap_err();
        assert_eq!(status.code(), Code::Unimplemented);
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.request_id, "request-1");
        assert_eq!(detail.reason_code, "capability_unadmitted");

        let health = application
            .get_health(Request::new(v1::HealthRequest {
                context: Some(v1::RequestContext {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: "health-observability".to_owned(),
                }),
            }))
            .await
            .unwrap()
            .into_inner();
        let observability = health.observability.unwrap();
        let build = health.build_identity.unwrap();
        assert_eq!(build.service_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(build.contract_sha256.len(), 64);
        assert_eq!(build.binary_sha256.len(), 64);
        assert_eq!(observability.query_started, 1);
        assert_eq!(observability.query_failed, 1);
        assert_eq!(observability.query_in_flight, 0);
        assert_eq!(observability.unary_concurrency_limit, 1);
        assert_eq!(observability.unary_concurrency_available, 1);
        assert_eq!(observability.blocking_concurrency_limit, 1);
        assert_eq!(observability.blocking_concurrency_available, 1);
    }

    #[tokio::test]
    async fn explicit_diagnostic_rpc_returns_records_without_promoting_admission() {
        let mut registry = OperationRegistry::all_unadmitted("evidence missing");
        registry
            .register_diagnostic_handler(
                Capability {
                    operation: Operation::TechnicalBars,
                    repository_admitted: false,
                    runtime_available: false,
                    provider: "Baidu".to_owned(),
                    exact_scope: "diagnostic daily bars".to_owned(),
                    blocker: Some("continuity is unproved".to_owned()),
                    diagnostic_available: false,
                },
                |_| {
                    Ok(QueryResult {
                        provider: "Baidu".to_owned(),
                        batch_id: "diagnostic-batch".to_owned(),
                        complete: true,
                        observed_at: "2026-08-15T00:00:00Z".to_owned(),
                        source_at: Some("2026-08-14".to_owned()),
                        records: vec![CanonicalPayload::new(
                            "magic.market.technical_bar",
                            1,
                            br#"{"ma5":null}"#.to_vec(),
                            1024,
                        )
                        .unwrap()],
                        repository_admitted: true,
                        diagnostic_blocker: None,
                    })
                },
            )
            .unwrap();
        let application =
            GrpcApplication::new(Arc::new(registry), 1024, 1, 1, Duration::from_secs(1), None)
                .unwrap();
        let mut request = request();
        request.get_mut().preferred_provider = "Baidu".to_owned();
        request.get_mut().allow_unadmitted = true;
        let response = application
            .technical_bars(request)
            .await
            .unwrap()
            .into_inner();
        assert_eq!(response.admission, v1::AdmissionState::Unadmitted as i32);
        assert!(!response.complete);
        assert_eq!(response.selected_provider, "Baidu");
        assert_eq!(response.records.len(), 1);
        assert_eq!(response.diagnostic_blocker, "continuity is unproved");
    }

    #[tokio::test]
    async fn deadline_releases_unary_capacity_but_keeps_abandoned_work_bounded() {
        let application = GrpcApplication::new(
            Arc::new(SlowGateway {
                delay: Duration::from_millis(150),
            }),
            1024,
            1,
            1,
            Duration::from_millis(20),
            None,
        )
        .unwrap();

        let status = application.realtime_quotes(request()).await.unwrap_err();
        assert_eq!(status.code(), Code::DeadlineExceeded);
        assert_eq!(application.unary.available_permits(), 1);
        assert_eq!(application.blocking.available_permits(), 0);
        let observability = application.observability.snapshot();
        assert_eq!(observability.query_timed_out, 1);
        assert_eq!(observability.query_failed, 1);
        assert_eq!(observability.query_in_flight, 0);

        tokio::time::timeout(Duration::from_secs(2), async {
            while application.blocking.available_permits() == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("blocking provider worker did not release its permit");
        assert_eq!(application.blocking.available_permits(), 1);
    }

    #[test]
    fn every_service_operation_has_an_exact_grpc_mapping() {
        let mapped = magic_market_service::ALL_OPERATIONS
            .iter()
            .copied()
            .map(grpc_operation)
            .collect::<Vec<_>>();
        assert_eq!(
            mapped.len(),
            magic_market_grpc_contracts::READ_OPERATIONS.len()
        );
        assert_eq!(mapped, magic_market_grpc_contracts::READ_OPERATIONS);
    }

    #[test]
    fn service_operation_names_match_proto_enum_names() {
        fn normalized(name: &str) -> String {
            name.chars()
                .filter(|character| *character != '_')
                .flat_map(char::to_lowercase)
                .collect()
        }
        for operation in magic_market_service::ALL_OPERATIONS.iter().copied() {
            let proto_name = grpc_operation(operation)
                .as_str_name()
                .strip_prefix("OPERATION_")
                .unwrap();
            assert_eq!(
                normalized(operation.as_str()),
                normalized(proto_name),
                "{operation:?}: service name {:?} diverges from proto {proto_name:?}",
                operation.as_str()
            );
        }
    }

    #[test]
    fn service_failure_record_names_the_request_operation_and_stage() {
        assert_eq!(
            service_failure_record(
                "request-1",
                Operation::LimitPools,
                "source_precondition_failed"
            ),
            "stage=source_precondition_failed request_id=\"request-1\" operation=limit_pools"
        );
        // The request ID is caller-supplied, so it is bounded and stripped of
        // control characters like every other logged identity.
        assert_eq!(
            service_failure_record("ab\r\ncd", Operation::GlobalNews, "internal"),
            "stage=internal request_id=\"abcd\" operation=global_news"
        );
    }

    #[test]
    fn query_failure_record_carries_closed_vocabulary_only() {
        assert_eq!(
            query_failure_record(
                "request-61",
                Operation::CurrentAuctionObservations,
                "provider_response_invalid",
                Code::FailedPrecondition,
                "HithinkFinance",
            ),
            "stage=provider_response_invalid request_id=\"request-61\" operation=current_auction_observations code=FailedPrecondition provider=\"HithinkFinance\""
        );
        // The request ID is caller-supplied, so it is bounded and stripped of
        // control characters like every other logged identity.
        assert_eq!(
            query_failure_record(
                "ab\r\ncd",
                Operation::GlobalNews,
                "internal",
                Code::Internal,
                "",
            ),
            "stage=internal request_id=\"abcd\" operation=global_news code=Internal provider=\"<empty>\""
        );
    }

    #[test]
    fn query_failure_reason_and_provider_match_the_caller_visible_trailer() {
        let status = status_from_error(
            "request-61",
            Operation::CurrentAuctionObservations,
            ServiceError::ProviderFailure {
                operation: Operation::CurrentAuctionObservations,
                provider: "HithinkFinance".to_owned(),
                kind: ProviderFailureKind::ResponseInvalid,
                provider_reason: "category=protocol".to_owned(),
                instruments: Vec::new(),
            },
        );
        let detail = v1::ErrorDetail::decode(
            status
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        let record = query_failure_record(
            "request-61",
            Operation::CurrentAuctionObservations,
            &detail.reason_code,
            status.code(),
            &detail.provider,
        );
        assert!(record.contains("stage=provider_response_invalid"));
        assert!(record.contains("operation=current_auction_observations"));
        assert!(record.contains("code=FailedPrecondition"));
        assert!(record.contains("provider=\"HithinkFinance\""));
        // BR-057: Provider-authored reason text never enters the record.
        assert!(!record.contains("category=protocol"));
    }

    #[test]
    fn internal_failure_is_scrubbed_for_the_caller_and_never_logged_verbatim() {
        // A message an operator must never see echoed into a log record: it is
        // Provider-derived text, which BR-057 keeps out of logs.
        let upstream = "Eastmoney protocol error: limit-pool source qdate 20260922";
        let status = status_from_error(
            "request-internal",
            Operation::LimitPools,
            ServiceError::Internal(upstream.to_owned()),
        );

        assert_eq!(status.code(), Code::Internal);
        assert_eq!(status.message(), "internal service error");
        assert!(!status.message().contains("qdate"));
        // The record is the only place this failure is visible at all, and it
        // stays bounded: classification and correlation key, no message.
        let record = service_failure_record("request-internal", Operation::LimitPools, "internal");
        assert_eq!(
            record,
            "stage=internal request_id=\"request-internal\" operation=limit_pools"
        );
        assert!(!record.contains("qdate"));
        assert!(!record.contains(upstream));
    }

    #[test]
    fn recorded_service_failure_arms_keep_their_caller_visible_status() {
        // These arms gained a record and nothing else: the status the caller
        // already received must be byte-identical.
        let precondition = status_from_error(
            "request-precondition",
            Operation::LimitPools,
            ServiceError::FailedPrecondition("source date does not match".to_owned()),
        );
        assert_eq!(precondition.code(), Code::FailedPrecondition);
        assert_eq!(precondition.message(), "source date does not match");
        let detail = v1::ErrorDetail::decode(
            precondition
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "source_precondition_failed");
        assert!(!detail.retryable);

        // A request fault the caller owns stays silent by design, so a
        // misbehaving client cannot become the server's log volume.
        let invalid = status_from_error(
            "request-invalid",
            Operation::LimitPools,
            ServiceError::InvalidRequest("payload is not valid JSON".to_owned()),
        );
        assert_eq!(invalid.code(), Code::InvalidArgument);
        assert_eq!(invalid.message(), "payload is not valid JSON");
    }

    #[test]
    fn provider_unavailable_is_recorded_from_both_arms_that_produce_it() {
        // `provider_unavailable` is the only reason code two arms produce, and
        // only the `ProviderFailure` arm recorded it. An operator filtering on the
        // reason code must see a record whichever arm fired, and the caller must
        // receive the same status either way.
        let reason =
            "HTTPS transport error: https://push2.eastmoney.com/api/qt/clist/get attempt 3";
        let transport = status_from_error(
            "request-transport",
            Operation::ProviderTopNRankings,
            ServiceError::Unavailable {
                operation: Operation::ProviderTopNRankings,
                reason: reason.to_owned(),
            },
        );
        assert_eq!(transport.code(), Code::Unavailable);
        assert_eq!(transport.message(), reason);
        let detail = v1::ErrorDetail::decode(
            transport
                .metadata()
                .get_bin(ERROR_DETAIL_METADATA_KEY)
                .unwrap()
                .to_bytes()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail.reason_code, "provider_unavailable");
        assert!(detail.retryable);

        // The record is bounded: the endpoint and the upstream text stay out of it.
        let record = service_failure_record(
            "request-transport",
            Operation::ProviderTopNRankings,
            "provider_unavailable",
        );
        assert_eq!(
            record,
            "stage=provider_unavailable request_id=\"request-transport\" \
             operation=provider_top_n_rankings"
        );
        assert!(!record.contains("clist"));
        assert!(!record.contains("HTTPS"));
    }
}

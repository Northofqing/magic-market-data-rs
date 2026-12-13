use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use magic_market_core::{AnomalyEvent, AnomalyTransition, AssetClass, Exchange};
use magic_market_grpc_contracts::v1;
use magic_market_grpc_contracts::PROTOCOL_VERSION;
use prost::Message;
use tokio::sync::{broadcast, mpsc, Mutex};
use tokio_stream::wrappers::{errors::BroadcastStreamRecvError, BroadcastStream, ReceiverStream};
use tokio_stream::{Stream, StreamExt};
use tonic::{Request, Response, Status, Streaming};

use crate::logging::{self, Level};

type EventResult = Result<v1::MarketEventEnvelope, Status>;
type SharedEvent = Arc<v1::MarketEventEnvelope>;
type EventStream = Pin<Box<dyn Stream<Item = EventResult> + Send + 'static>>;
type CommandStream = Pin<Box<dyn Stream<Item = Result<v1::AgentCommand, Status>> + Send>>;

#[derive(Clone)]
pub(crate) struct EventHub {
    inner: Arc<Mutex<HubState>>,
    live: broadcast::Sender<SharedEvent>,
    max_subscribers: usize,
    replay_max_events: usize,
    replay_max_bytes: usize,
    maximum_payload_bytes: usize,
    agent_command_capacity: usize,
    agent_heartbeat_timeout: Duration,
    terminal_watchlist_block: Option<PathBuf>,
}

/// Fixed cursor generation for server-originated (`publish_local`) events.
/// The local lane is sequence-independent from every agent generation.
const LOCAL_EVENT_GENERATION: &str = "server-internal";

struct HubState {
    generation: Option<String>,
    latest_sequence: u64,
    local_sequence: u64,
    replay_bytes: usize,
    replay: VecDeque<SharedEvent>,
    agent_session: Option<u64>,
    agent_commands: Option<mpsc::Sender<Result<v1::AgentCommand, Status>>>,
    maximum_watchlist_instruments: u32,
    desired_watchlist_revision: u64,
    desired_instruments: Vec<String>,
    applied_watchlist_revision: u64,
    applied_instruments: Vec<String>,
    next_session: u64,
    agent_connections_total: u64,
    agent_disconnects_total: u64,
    events_published_total: u64,
    replay_evictions_total: u64,
}

struct EventFilter {
    instruments: Vec<String>,
    event_kinds: Vec<String>,
}

impl EventFilter {
    fn from_wire(filter: Option<v1::EventFilter>) -> Result<Self, Status> {
        let mut filter = filter.unwrap_or_default();
        // Prepare membership lookups once, before acquiring the hub lock.
        for values in [&mut filter.instruments, &mut filter.event_kinds] {
            if values.iter().any(|value| value.trim().is_empty()) {
                return Err(Status::invalid_argument(
                    "event filter values must not be empty",
                ));
            }
            values.sort_unstable();
            values.dedup();
        }
        Ok(Self {
            instruments: filter.instruments,
            event_kinds: filter.event_kinds,
        })
    }

    fn matches(&self, event: &v1::MarketEventEnvelope) -> bool {
        (self.instruments.is_empty() || self.instruments.binary_search(&event.instrument).is_ok())
            && (self.event_kinds.is_empty()
                || self.event_kinds.binary_search(&event.event_kind).is_ok())
    }
}

struct SubscriberStream {
    inner: BroadcastStream<SharedEvent>,
    filter: EventFilter,
    last_cursor: Option<v1::EventCursor>,
    terminated: bool,
}

impl Stream for SubscriberStream {
    type Item = EventResult;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.terminated {
            return Poll::Ready(None);
        }
        loop {
            match Pin::new(&mut self.inner).poll_next(context) {
                Poll::Ready(Some(Ok(event))) => {
                    if !self.filter.matches(&event) {
                        continue;
                    }
                    self.last_cursor = event.cursor.clone();
                    return Poll::Ready(Some(Ok(Arc::unwrap_or_clone(event))));
                }
                Poll::Ready(Some(Err(BroadcastStreamRecvError::Lagged(skipped)))) => {
                    self.terminated = true;
                    let cursor = self
                        .last_cursor
                        .as_ref()
                        .map(|value| format!("{}:{}", value.generation, value.sequence))
                        .unwrap_or_else(|| "none".to_owned());
                    logging::event(
                        Level::Warn,
                        "grpc_events",
                        "subscriber_lagged",
                        format_args!("skipped={skipped} last_cursor={cursor}"),
                    );
                    return Poll::Ready(Some(Err(Status::resource_exhausted(format!(
                        "subscriber queue lagged by {skipped} events; last_cursor={cursor}"
                    )))));
                }
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl EventHub {
    pub(crate) fn new(
        max_subscribers: usize,
        subscriber_queue_capacity: usize,
        replay_max_events: usize,
        replay_max_bytes: usize,
        maximum_payload_bytes: usize,
        agent_command_capacity: usize,
        agent_heartbeat_timeout: Duration,
    ) -> Result<Self, &'static str> {
        if max_subscribers == 0
            || subscriber_queue_capacity == 0
            || replay_max_events == 0
            || replay_max_bytes == 0
            || maximum_payload_bytes == 0
            || agent_command_capacity == 0
            || agent_heartbeat_timeout.is_zero()
        {
            return Err("event hub limits must be positive");
        }
        let (live, _) = broadcast::channel(subscriber_queue_capacity);
        Ok(Self {
            inner: Arc::new(Mutex::new(HubState {
                generation: None,
                latest_sequence: 0,
                local_sequence: 0,
                replay_bytes: 0,
                replay: VecDeque::new(),
                agent_session: None,
                agent_commands: None,
                maximum_watchlist_instruments: 0,
                desired_watchlist_revision: 0,
                desired_instruments: Vec::new(),
                applied_watchlist_revision: 0,
                applied_instruments: Vec::new(),
                next_session: 1,
                agent_connections_total: 0,
                agent_disconnects_total: 0,
                events_published_total: 0,
                replay_evictions_total: 0,
            })),
            live,
            max_subscribers,
            replay_max_events,
            replay_max_bytes,
            maximum_payload_bytes,
            agent_command_capacity,
            agent_heartbeat_timeout,
            terminal_watchlist_block: None,
        })
    }

    pub(crate) fn with_terminal_watchlist(mut self, block_file: PathBuf) -> Self {
        self.terminal_watchlist_block = Some(block_file);
        self
    }

    async fn connect_agent(
        &self,
        hello: &v1::AgentHello,
        commands: mpsc::Sender<Result<v1::AgentCommand, Status>>,
    ) -> Result<(u64, u64, Option<v1::AgentConfigureWatchlist>), Status> {
        validate_hello(hello, self.maximum_payload_bytes)?;
        let mut state = self.inner.lock().await;
        if state.agent_session.is_some() {
            return Err(Status::already_exists(
                "a TDX agent stream is already active",
            ));
        }
        let adopts_agent_watchlist = state.desired_instruments.is_empty();
        if !adopts_agent_watchlist {
            if hello.watchlist_revision > state.desired_watchlist_revision {
                return Err(Status::failed_precondition(
                    "agent watchlist revision is ahead of the server revision",
                ));
            }
            if hello.watchlist_revision == state.desired_watchlist_revision
                && hello.watchlist_instruments != state.desired_instruments
            {
                return Err(Status::failed_precondition(
                    "agent watchlist contradicts the server revision",
                ));
            }
        }
        let resuming = state.generation.as_deref() == Some(&hello.terminal_generation);
        if resuming
            && (hello.watchlist_revision != state.applied_watchlist_revision
                || hello.watchlist_instruments != state.applied_instruments)
        {
            return Err(Status::failed_precondition(
                "changed watchlist requires a new terminal generation",
            ));
        }
        let session = state.next_session;
        state.next_session = session
            .checked_add(1)
            .ok_or_else(|| Status::resource_exhausted("agent session identifier exhausted"))?;
        if !resuming {
            state.replay_evictions_total = state
                .replay_evictions_total
                .saturating_add(usize_to_u64(state.replay.len()));
            state.generation = Some(hello.terminal_generation.clone());
            state.latest_sequence = 0;
            state.replay_bytes = 0;
            state.replay.clear();
        }
        state.agent_session = Some(session);
        state.agent_connections_total = state.agent_connections_total.saturating_add(1);
        state.agent_commands = Some(commands);
        state.maximum_watchlist_instruments = hello.maximum_watchlist_instruments;
        if adopts_agent_watchlist {
            state.desired_watchlist_revision = hello.watchlist_revision;
            state.desired_instruments = hello.watchlist_instruments.clone();
        }
        state.applied_watchlist_revision = hello.watchlist_revision;
        state.applied_instruments = hello.watchlist_instruments.clone();
        let configure = (state.applied_watchlist_revision != state.desired_watchlist_revision
            || state.applied_instruments != state.desired_instruments)
            .then(|| v1::AgentConfigureWatchlist {
                revision: state.desired_watchlist_revision,
                instruments: state.desired_instruments.clone(),
            });
        let accepted_sequence = state.latest_sequence;
        drop(state);
        logging::event(
            Level::Info,
            "grpc_events",
            "agent_connected",
            format_args!(
                "session={session} generation={} accepted_sequence={accepted_sequence} watchlist_revision={} instrument_count={}",
                hello.terminal_generation,
                hello.watchlist_revision,
                hello.watchlist_instruments.len()
            ),
        );
        Ok((session, accepted_sequence, configure))
    }

    async fn disconnect_agent(&self, session: u64) {
        let mut state = self.inner.lock().await;
        let disconnected = state.agent_session == Some(session);
        let generation = state.generation.clone().unwrap_or_default();
        if disconnected {
            state.agent_session = None;
            state.agent_commands = None;
            state.maximum_watchlist_instruments = 0;
            state.agent_disconnects_total = state.agent_disconnects_total.saturating_add(1);
        }
        drop(state);
        if disconnected {
            logging::event(
                Level::Warn,
                "grpc_events",
                "agent_disconnected",
                format_args!("session={session} generation={generation}"),
            );
        }
    }

    async fn set_watchlist(
        &self,
        request_id: String,
        instruments: Vec<String>,
    ) -> Result<v1::SetWatchlistResponse, Status> {
        let mut state = self.inner.lock().await;
        if state.agent_session.is_none() || state.maximum_watchlist_instruments == 0 {
            return Err(Status::unavailable("no TDX agent is active"));
        }
        let maximum = usize::try_from(state.maximum_watchlist_instruments)
            .map_err(|_| Status::internal("agent watchlist maximum is not representable"))?;
        magic_market_grpc_contracts::validate_monitor_watchlist(&instruments, maximum)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        if let Some(block_file) = &self.terminal_watchlist_block {
            mirror_terminal_watchlist(block_file, &instruments)?;
            logging::event(
                Level::Info,
                "grpc_events",
                "watchlist_mirrored",
                format_args!(
                    "request_id={request_id} path={} instrument_count={}",
                    block_file.display(),
                    instruments.len()
                ),
            );
        }
        if instruments == state.desired_instruments {
            return Ok(v1::SetWatchlistResponse {
                request_id,
                desired_revision: state.desired_watchlist_revision,
                state: "unchanged".to_owned(),
                instruments,
            });
        }
        let revision = state
            .desired_watchlist_revision
            .checked_add(1)
            .ok_or_else(|| Status::resource_exhausted("watchlist revision exhausted"))?;
        let command = v1::AgentCommand {
            body: Some(v1::agent_command::Body::ConfigureWatchlist(
                v1::AgentConfigureWatchlist {
                    revision,
                    instruments: instruments.clone(),
                },
            )),
        };
        state
            .agent_commands
            .as_ref()
            .ok_or_else(|| Status::unavailable("TDX agent command stream is unavailable"))?
            .try_send(Ok(command))
            .map_err(|_| Status::resource_exhausted("TDX agent command queue is unavailable"))?;
        state.desired_watchlist_revision = revision;
        state.desired_instruments = instruments.clone();
        Ok(v1::SetWatchlistResponse {
            request_id,
            desired_revision: revision,
            state: "restarting".to_owned(),
            instruments,
        })
    }

    async fn heartbeat(
        &self,
        session: u64,
        generation: &str,
        last_sequence: u64,
    ) -> Result<u64, Status> {
        let state = self.inner.lock().await;
        if state.agent_session != Some(session) || state.generation.as_deref() != Some(generation) {
            return Err(Status::failed_precondition(
                "heartbeat does not match the active agent generation",
            ));
        }
        if last_sequence != state.latest_sequence {
            return Err(Status::failed_precondition(
                "heartbeat cursor does not equal the server cursor",
            ));
        }
        Ok(state.latest_sequence)
    }

    async fn publish(&self, session: u64, event: v1::MarketEventEnvelope) -> Result<u64, Status> {
        let cursor = validate_event(&event, self.maximum_payload_bytes, Publisher::Agent)?;
        let sequence = cursor.sequence;
        let encoded_len = event.encoded_len();
        self.check_event_size(encoded_len)?;
        let mut state = self.inner.lock().await;
        if state.agent_session != Some(session) {
            return Err(Status::failed_precondition(
                "agent session is no longer active",
            ));
        }
        if state.generation.as_deref() != Some(cursor.generation.as_str()) {
            return Err(Status::failed_precondition(
                "event generation does not match agent hello",
            ));
        }
        let expected = state
            .latest_sequence
            .checked_add(1)
            .ok_or_else(|| Status::resource_exhausted("event sequence exhausted"))?;
        if cursor.sequence != expected {
            return Err(Status::failed_precondition(format!(
                "event sequence must be exactly {expected}"
            )));
        }
        state.replay_bytes = state
            .replay_bytes
            .checked_add(encoded_len)
            .ok_or_else(|| Status::resource_exhausted("replay byte accounting overflow"))?;
        state.latest_sequence = sequence;
        state.events_published_total = state.events_published_total.saturating_add(1);
        let event = Arc::new(event);
        state.replay.push_back(Arc::clone(&event));
        while state.replay.len() > self.replay_max_events
            || state.replay_bytes > self.replay_max_bytes
        {
            if let Some(removed) = state.replay.pop_front() {
                state.replay_bytes = state.replay_bytes.saturating_sub(removed.encoded_len());
                state.replay_evictions_total = state.replay_evictions_total.saturating_add(1);
            }
        }
        // Publish before releasing the same lock used by subscribe_from.
        // A subscriber acknowledging this sequence must not receive it again.
        let _ = self.live.send(event);
        Ok(sequence)
    }

    fn check_event_size(&self, encoded_len: usize) -> Result<(), Status> {
        if encoded_len > self.replay_max_bytes {
            return Err(Status::resource_exhausted(
                "event exceeds the complete replay byte budget",
            ));
        }
        Ok(())
    }

    /// Publish a server-originated event without an agent session.
    ///
    /// Used for in-process degradation notices (e.g. T0Evidence degraded
    /// evidence). Local events live in their own sequence lane under the fixed
    /// `server-internal` generation and never touch the agent-owned
    /// `latest_sequence` domain: sharing that lane consumed sequence numbers
    /// the agent could not know about, so the agent's next publish failed the
    /// exact-continuity check and the server stopped the agent (production
    /// incident 2026-10-14, "event sequence must be exactly 293"). Local
    /// events are broadcast live but are NOT replayable: the replay buffer
    /// stays a pure agent-generation lane, so `replay_after` keeps meaning
    /// "after agent sequence N". Subscribers must track cursors per
    /// cursor.generation label.
    pub(crate) async fn publish_local(
        &self,
        mut event: v1::MarketEventEnvelope,
    ) -> Result<u64, Status> {
        let mut state = self.inner.lock().await;
        // Assign, validate and record the bump in the SAME locked section: no
        // peer can observe a reused or unrecorded local sequence.
        let sequence = state
            .local_sequence
            .checked_add(1)
            .ok_or_else(|| Status::resource_exhausted("local event sequence exhausted"))?;
        let cursor = event
            .cursor
            .as_mut()
            .ok_or_else(|| Status::invalid_argument("event cursor is required"))?;
        cursor.sequence = sequence;
        cursor.generation = LOCAL_EVENT_GENERATION.to_owned();
        validate_event(&event, self.maximum_payload_bytes, Publisher::Server)?;
        self.check_event_size(event.encoded_len())?;
        state.local_sequence = sequence;
        state.events_published_total = state.events_published_total.saturating_add(1);
        let _ = self.live.send(Arc::new(event));
        Ok(sequence)
    }

    async fn subscribe_from(
        &self,
        after: Option<v1::EventCursor>,
        filter: EventFilter,
    ) -> Result<SubscriberStream, Status> {
        let state = self.inner.lock().await;
        if self.live.receiver_count() >= self.max_subscribers {
            let active_subscribers = self.live.receiver_count();
            drop(state);
            logging::event(
                Level::Warn,
                "grpc_events",
                "subscriber_rejected",
                format_args!(
                    "reason=maximum_subscribers active_subscribers={active_subscribers} limit={}",
                    self.max_subscribers
                ),
            );
            return Err(Status::resource_exhausted(
                "maximum subscriber count reached",
            ));
        }
        validate_live_cursor(after.as_ref(), &state)?;
        let receiver = self.live.subscribe();
        drop(state);
        Ok(SubscriberStream {
            inner: BroadcastStream::new(receiver),
            filter,
            last_cursor: after,
            terminated: false,
        })
    }

    async fn replay_after(
        &self,
        after: Option<&v1::EventCursor>,
        filter: &EventFilter,
    ) -> Result<Vec<SharedEvent>, Status> {
        let state = self.inner.lock().await;
        let generation = state
            .generation
            .as_deref()
            .ok_or_else(|| Status::failed_precondition("no TDX terminal generation is active"))?;
        let start = match after {
            Some(cursor) => {
                if cursor.generation != generation {
                    return Err(Status::failed_precondition(
                        "replay generation does not match",
                    ));
                }
                if cursor.sequence > state.latest_sequence {
                    return Err(Status::failed_precondition(
                        "replay cursor is ahead of the stream",
                    ));
                }
                // Exact-next insertion and front-only eviction leave a contiguous
                // suffix. Check the distance before converting it to an index.
                usize::try_from(state.latest_sequence - cursor.sequence)
                    .ok()
                    .and_then(|pending| state.replay.len().checked_sub(pending))
                    .ok_or_else(|| {
                        Status::out_of_range("replay cursor is older than retained data")
                    })?
            }
            None => 0,
        };
        Ok(state
            .replay
            .range(start..)
            .filter(|event| filter.matches(event))
            .cloned()
            .collect())
    }

    pub(crate) async fn listener_status(&self, request_id: String) -> v1::ListenerStatusResponse {
        let state = self.inner.lock().await;
        let generation = state.generation.clone().unwrap_or_default();
        let latest = state.generation.as_ref().map(|value| v1::EventCursor {
            generation: value.clone(),
            sequence: state.latest_sequence,
        });
        let replay_oldest = state.replay.front().and_then(|event| event.cursor.clone());
        v1::ListenerStatusResponse {
            request_id,
            state: if state.agent_session.is_some() {
                "agent_connected_production".to_owned()
            } else if state.generation.is_some() {
                "agent_disconnected".to_owned()
            } else {
                "waiting_for_agent".to_owned()
            },
            terminal_generation: generation,
            latest,
            capabilities: Vec::new(),
            desired_watchlist_revision: state.desired_watchlist_revision,
            desired_instruments: state.desired_instruments.clone(),
            applied_watchlist_revision: state.applied_watchlist_revision,
            applied_instruments: state.applied_instruments.clone(),
            maximum_watchlist_instruments: state.maximum_watchlist_instruments,
            admitted_event_families: vec![
                "local_terminal_price".to_owned(),
                "local_terminal_cumulative_volume".to_owned(),
                "local_terminal_cumulative_amount".to_owned(),
                "local_terminal_previous_close".to_owned(),
                "local_terminal_ohlc".to_owned(),
                "local_price_change_anomaly".to_owned(),
                "local_amount_change_anomaly".to_owned(),
                "local_volume_change_anomaly".to_owned(),
            ],
            replay_oldest,
            replay_event_count: usize_to_u64(state.replay.len()),
            replay_bytes: usize_to_u64(state.replay_bytes),
            active_subscribers: usize_to_u64(self.live.receiver_count()),
            agent_connections_total: state.agent_connections_total,
            agent_disconnects_total: state.agent_disconnects_total,
            events_published_total: state.events_published_total,
            replay_evictions_total: state.replay_evictions_total,
        }
    }
}

fn usize_to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn validate_live_cursor(after: Option<&v1::EventCursor>, state: &HubState) -> Result<(), Status> {
    let Some(after) = after else {
        return Ok(());
    };
    let generation = state
        .generation
        .as_deref()
        .ok_or_else(|| Status::failed_precondition("no TDX terminal generation is active"))?;
    if after.generation != generation {
        return Err(Status::failed_precondition(
            "subscription generation does not match",
        ));
    }
    if after.sequence != state.latest_sequence {
        return Err(Status::failed_precondition(
            "subscription cursor must equal the current cursor; replay gaps first",
        ));
    }
    Ok(())
}

fn validate_hello(hello: &v1::AgentHello, maximum_payload_bytes: usize) -> Result<(), Status> {
    if hello.protocol_version != PROTOCOL_VERSION {
        return Err(Status::invalid_argument(
            "unsupported agent protocol version",
        ));
    }
    if hello.agent_id.trim().is_empty() || hello.terminal_generation.trim().is_empty() {
        return Err(Status::invalid_argument(
            "agent_id and terminal_generation are required",
        ));
    }
    if hello.terminal_generation == LOCAL_EVENT_GENERATION {
        return Err(Status::invalid_argument(
            "terminal generation is reserved for server events",
        ));
    }
    let evidence = hello
        .terminal_evidence
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("terminal evidence is required"))?;
    magic_market_grpc_contracts::validate_payload(evidence, maximum_payload_bytes)
        .map_err(|error| Status::invalid_argument(error.to_string()))?;
    let maximum = usize::try_from(hello.maximum_watchlist_instruments)
        .map_err(|_| Status::invalid_argument("agent watchlist maximum is not representable"))?;
    magic_market_grpc_contracts::validate_monitor_watchlist(&hello.watchlist_instruments, maximum)
        .map_err(|error| Status::invalid_argument(error.to_string()))
}

// Selected by the call site, never by a field supplied on the wire.
enum Publisher {
    Agent,
    Server,
}

fn validate_event(
    event: &v1::MarketEventEnvelope,
    maximum_payload_bytes: usize,
    publisher: Publisher,
) -> Result<&v1::EventCursor, Status> {
    if event.protocol_version != PROTOCOL_VERSION
        || event.event_id.trim().is_empty()
        || event.event_kind.trim().is_empty()
        || event.instrument.trim().is_empty()
        || event.observed_at.trim().is_empty()
    {
        return Err(Status::invalid_argument(
            "event identity fields are invalid",
        ));
    }
    if matches!(publisher, Publisher::Agent)
        && event.provider != "LocalTerminal"
        && event.provider != "LocalAnalysis"
    {
        return Err(Status::permission_denied(
            "TDX agent provider is outside its boundary",
        ));
    }
    let cursor = event
        .cursor
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("event cursor is required"))?;
    if cursor.generation.trim().is_empty() || cursor.sequence == 0 {
        return Err(Status::invalid_argument("event cursor is invalid"));
    }
    let payload = event
        .payload
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("event payload is required"))?;
    magic_market_grpc_contracts::validate_payload(payload, maximum_payload_bytes)
        .map_err(|error| Status::invalid_argument(error.to_string()))?;
    match (publisher, v1::AdmissionState::try_from(event.admission)) {
        (Publisher::Agent, Ok(v1::AdmissionState::Admitted)) => {
            validate_admitted_tdx_event(event, payload)?;
        }
        (Publisher::Server, Ok(v1::AdmissionState::Admitted))
        | (_, Ok(v1::AdmissionState::Unadmitted)) => {}
        _ => return Err(Status::invalid_argument("event admission state is invalid")),
    }
    Ok(cursor)
}

fn validate_admitted_tdx_event(
    event: &v1::MarketEventEnvelope,
    payload: &v1::CanonicalPayload,
) -> Result<(), Status> {
    let expected_schema = format!("magic.market.monitor.{}", event.event_kind);
    if payload.schema != expected_schema || payload.schema_version != 1 {
        return Err(Status::invalid_argument(
            "admitted TDX payload schema does not match its event kind",
        ));
    }
    let document: serde_json::Value = serde_json::from_slice(&payload.data)
        .map_err(|_| Status::invalid_argument("admitted TDX payload is not JSON"))?;
    if document.get("type").and_then(serde_json::Value::as_str) != Some(event.event_kind.as_str())
        || document
            .get("instrument")
            .and_then(serde_json::Value::as_str)
            != Some(event.instrument.as_str())
    {
        return Err(Status::invalid_argument(
            "admitted TDX payload identity does not match the envelope",
        ));
    }
    if event.provider == "LocalAnalysis" {
        return validate_admitted_analysis_event(event, &document);
    }
    if event.provider != "LocalTerminal" {
        return Err(Status::failed_precondition(
            "admitted TDX provider is outside the local terminal boundary",
        ));
    }
    let admitted = match event.event_kind.as_str() {
        "observation" => {
            let price = admitted_json_field(&document, "price_admitted", "price")?;
            let volume = admitted_json_field(&document, "volume_admitted", "cumulative_volume")?;
            price || volume
        }
        "snapshot_observation" => {
            let amount = admitted_json_field(&document, "amount_admitted", "cumulative_amount")?;
            let previous_close =
                admitted_json_field(&document, "previous_close_admitted", "previous_close")?;
            let ohlc = admitted_json_fields(&document, "ohlc_admitted", &["open", "high", "low"])?;
            amount || previous_close || ohlc
        }
        "trading_status" => {
            let admitted = document
                .get("status_admitted")
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(|| Status::invalid_argument("TDX admission marker is missing"))?;
            if admitted
                && (document
                    .get("suspended")
                    .and_then(serde_json::Value::as_bool)
                    .is_none()
                    || document
                        .get("status_date")
                        .and_then(serde_json::Value::as_str)
                        .is_none())
            {
                return Err(Status::invalid_argument(
                    "TDX admitted trading-status value is missing",
                ));
            }
            admitted
        }
        _ => false,
    };
    if !admitted {
        return Err(Status::failed_precondition(
            "TDX event kind or family is not repository-admitted",
        ));
    }
    Ok(())
}

fn validate_admitted_analysis_event(
    envelope: &v1::MarketEventEnvelope,
    document: &serde_json::Value,
) -> Result<(), Status> {
    if envelope.event_kind != "analysis"
        || !envelope.source_at.is_empty()
        || document
            .get("admitted")
            .and_then(serde_json::Value::as_bool)
            != Some(true)
    {
        return Err(Status::failed_precondition(
            "admitted LocalAnalysis requires an observation-time analysis payload",
        ));
    }
    let update = document
        .get("update")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| Status::invalid_argument("analysis update is missing"))?;
    let family = update
        .get("family")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Status::invalid_argument("analysis family is missing"))?;
    let revision = update
        .get("rule_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| Status::invalid_argument("analysis rule version is missing"))?;
    let anomaly: AnomalyEvent = serde_json::from_value(
        update
            .get("anomaly_event")
            .cloned()
            .ok_or_else(|| Status::invalid_argument("analysis anomaly_event is missing"))?,
    )
    .map_err(|_| Status::invalid_argument("analysis anomaly_event is invalid"))?;
    let expected_rule = match family {
        "price" => "local_price_change",
        "amount" => "local_amount_spike",
        "volume" => "local_volume_spike",
        _ => return Err(Status::invalid_argument("analysis family is invalid")),
    };
    if anomaly.rule().id() != expected_rule
        || u64::from(anomaly.rule().revision()) != revision
        || !matches!(
            anomaly.transition(),
            AnomalyTransition::Triggered | AnomalyTransition::Rearmed
        )
        || canonical_equity_label(anomaly.instrument()) != envelope.instrument
        || anomaly.event_id().as_str() != envelope.event_id
        || anomaly.derived_evidence().observed_at() != envelope.observed_at
    {
        return Err(Status::invalid_argument(
            "analysis anomaly identity does not match its envelope",
        ));
    }
    Ok(())
}

fn canonical_equity_label(instrument: &magic_market_core::InstrumentId) -> String {
    let exchange = match instrument.exchange() {
        Exchange::Shanghai => "SH",
        Exchange::Shenzhen => "SZ",
        Exchange::Beijing => "BJ",
    };
    let asset_class = match instrument.asset_class() {
        AssetClass::Equity => "EQUITY",
        _ => "INVALID",
    };
    format!("{asset_class}:{exchange}:{}", instrument.code())
}

fn admitted_json_field(
    document: &serde_json::Value,
    admission_field: &str,
    value_field: &str,
) -> Result<bool, Status> {
    let admitted = document
        .get(admission_field)
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| Status::invalid_argument("TDX admission marker is missing"))?;
    if admitted
        && document
            .get(value_field)
            .and_then(serde_json::Value::as_str)
            .is_none()
    {
        return Err(Status::invalid_argument(
            "TDX admitted family value is missing",
        ));
    }
    Ok(admitted)
}

fn admitted_json_fields(
    document: &serde_json::Value,
    admission_field: &str,
    value_fields: &[&str],
) -> Result<bool, Status> {
    let admitted = document
        .get(admission_field)
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| Status::invalid_argument("TDX admission marker is missing"))?;
    if admitted
        && !value_fields.iter().all(|value_field| {
            document
                .get(*value_field)
                .and_then(serde_json::Value::as_str)
                .is_some()
        })
    {
        return Err(Status::invalid_argument(
            "TDX admitted family values are incomplete",
        ));
    }
    Ok(admitted)
}

fn validate_context(context: Option<&v1::RequestContext>) -> Result<&v1::RequestContext, Status> {
    let context = context.ok_or_else(|| Status::invalid_argument("request context is required"))?;
    if context.protocol_version != PROTOCOL_VERSION || context.request_id.trim().is_empty() {
        return Err(Status::invalid_argument("request context is invalid"));
    }
    Ok(context)
}

/// Mirrors the monitor watchlist into the TDX self-selected block file.
///
/// The file is a CRLF ASCII list of `<market><six-digit code>` entries; market
/// prefix 1 is Shanghai and 0 is Shenzhen. Beijing prefix is unverified, so a
/// BJ entry rejects the whole call instead of being guessed. The file is
/// replaced atomically after a timestamped backup, and `zxgmore.dat` is never
/// touched (the client rebuilds it on restart).
fn mirror_terminal_watchlist(block_file: &Path, instruments: &[String]) -> Result<(), Status> {
    let mut entries = Vec::with_capacity(instruments.len());
    for instrument in instruments {
        let mut parts = instrument.split(':');
        let _asset = parts.next();
        let exchange = parts.next().unwrap_or_default();
        let code = parts.next().unwrap_or_default();
        let prefix = match exchange {
            "SH" => "1",
            "SZ" => "0",
            "BJ" => {
                return Err(Status::failed_precondition(
                    "terminal watchlist cannot represent Beijing instruments",
                ))
            }
            _ => {
                return Err(Status::failed_precondition(
                    "terminal watchlist exchange is unsupported",
                ))
            }
        };
        entries.push(format!("{prefix}{code}"));
    }

    let current = std::fs::read(block_file)
        .map_err(|error| Status::internal(format!("terminal watchlist read failed: {error}")))?;
    if !current.is_ascii() {
        return Err(Status::failed_precondition(
            "terminal watchlist is not ASCII",
        ));
    }
    let text = std::str::from_utf8(&current)
        .map_err(|_| Status::failed_precondition("terminal watchlist is not ASCII"))?;
    let mut existing = Vec::new();
    for line in text.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        if bytes.len() != 7
            || !bytes[0].is_ascii_digit()
            || !bytes[1..].iter().all(u8::is_ascii_digit)
        {
            return Err(Status::failed_precondition(
                "terminal watchlist contains an unrecognized entry",
            ));
        }
        existing.push(line.to_owned());
    }
    if existing == entries {
        return Ok(());
    }

    let parent = block_file
        .parent()
        .ok_or_else(|| Status::internal("terminal watchlist has no parent directory"))?;
    let backup_dir = parent.join("watchlist-backups");
    std::fs::create_dir_all(&backup_dir)
        .map_err(|error| Status::internal(format!("terminal backup directory failed: {error}")))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let backup = backup_dir.join(format!("zxg-{stamp}.blk"));
    std::fs::copy(block_file, &backup)
        .map_err(|error| Status::internal(format!("terminal watchlist backup failed: {error}")))?;

    let mut data = String::new();
    for entry in &entries {
        data.push_str(entry);
        data.push_str("\r\n");
    }
    let temporary = block_file.with_file_name("zxg.blk.tmp");
    let mut file = std::fs::File::create(&temporary).map_err(|error| {
        Status::internal(format!("terminal watchlist temp file failed: {error}"))
    })?;
    file.write_all(data.as_bytes())
        .map_err(|error| Status::internal(format!("terminal watchlist write failed: {error}")))?;
    file.sync_all()
        .map_err(|error| Status::internal(format!("terminal watchlist sync failed: {error}")))?;
    std::fs::rename(&temporary, block_file)
        .map_err(|error| Status::internal(format!("terminal watchlist replace failed: {error}")))?;
    Ok(())
}

#[tonic::async_trait]
impl v1::market_event_service_server::MarketEventService for EventHub {
    type SubscribeStream = EventStream;
    type ReplayStream = EventStream;

    async fn subscribe(
        &self,
        request: Request<v1::SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let request = request.into_inner();
        validate_context(request.context.as_ref())?;
        let filter = EventFilter::from_wire(request.filter)?;
        let stream = self.subscribe_from(request.after, filter).await?;
        Ok(Response::new(Box::pin(stream)))
    }

    async fn replay(
        &self,
        request: Request<v1::ReplayRequest>,
    ) -> Result<Response<Self::ReplayStream>, Status> {
        let request = request.into_inner();
        validate_context(request.context.as_ref())?;
        let filter = EventFilter::from_wire(request.filter)?;
        let events = self.replay_after(request.after.as_ref(), &filter).await?;
        Ok(Response::new(Box::pin(tokio_stream::iter(
            events.into_iter().map(Arc::unwrap_or_clone).map(Ok),
        ))))
    }

    async fn get_listener_status(
        &self,
        request: Request<v1::ListenerStatusRequest>,
    ) -> Result<Response<v1::ListenerStatusResponse>, Status> {
        let request = request.into_inner();
        let context = validate_context(request.context.as_ref())?;
        Ok(Response::new(
            self.listener_status(context.request_id.clone()).await,
        ))
    }

    async fn set_watchlist(
        &self,
        request: Request<v1::SetWatchlistRequest>,
    ) -> Result<Response<v1::SetWatchlistResponse>, Status> {
        let request = request.into_inner();
        let context = validate_context(request.context.as_ref())?;
        Ok(Response::new(
            self.set_watchlist(context.request_id.clone(), request.instruments)
                .await?,
        ))
    }
}

fn agent_ack(generation: &str, accepted_sequence: u64) -> v1::AgentCommand {
    v1::AgentCommand {
        body: Some(v1::agent_command::Body::Ack(v1::AgentAck {
            terminal_generation: generation.to_owned(),
            accepted_sequence,
        })),
    }
}

#[tonic::async_trait]
impl v1::tdx_agent_service_server::TdxAgentService for EventHub {
    type OpenStreamStream = CommandStream;

    async fn open_stream(
        &self,
        request: Request<Streaming<v1::AgentMessage>>,
    ) -> Result<Response<Self::OpenStreamStream>, Status> {
        let mut incoming = request.into_inner();
        let first = tokio::time::timeout(self.agent_heartbeat_timeout, incoming.message())
            .await
            .map_err(|_| Status::deadline_exceeded("agent hello deadline exceeded"))??
            .ok_or_else(|| Status::invalid_argument("agent hello is required"))?;
        let hello = match first.body {
            Some(v1::agent_message::Body::Hello(hello)) => hello,
            _ => {
                return Err(Status::invalid_argument(
                    "first agent message must be hello",
                ))
            }
        };
        let (commands, receiver) = mpsc::channel(self.agent_command_capacity);
        let (session, accepted_sequence, pending_configuration) =
            self.connect_agent(&hello, commands.clone()).await?;
        let generation = hello.terminal_generation;
        // Handshake frames always precede queued commands, even with one
        // queue slot. No fallible enqueue can strand a registered session.
        let handshake = std::iter::once(agent_ack(&generation, accepted_sequence))
            .chain(pending_configuration.map(|configuration| v1::AgentCommand {
                body: Some(v1::agent_command::Body::ConfigureWatchlist(configuration)),
            }))
            .map(Ok);
        let stream = tokio_stream::iter(handshake).chain(ReceiverStream::new(receiver));
        let hub = self.clone();
        let agent_heartbeat_timeout = self.agent_heartbeat_timeout;
        tokio::spawn(async move {
            loop {
                let message =
                    match tokio::time::timeout(agent_heartbeat_timeout, incoming.message()).await {
                        Ok(Ok(Some(message))) => message,
                        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => break,
                    };
                let outcome = match message.body {
                    Some(v1::agent_message::Body::Event(event)) => hub
                        .publish(session, event)
                        .await
                        .map(|sequence| agent_ack(&generation, sequence)),
                    Some(v1::agent_message::Body::Heartbeat(heartbeat)) => hub
                        .heartbeat(
                            session,
                            &heartbeat.terminal_generation,
                            heartbeat.last_sequence,
                        )
                        .await
                        .map(|sequence| agent_ack(&generation, sequence)),
                    _ => Err(Status::invalid_argument("agent stream message is invalid")),
                };
                match outcome {
                    Ok(command) => {
                        if commands.try_send(Ok(command)).is_err() {
                            break;
                        }
                    }
                    Err(status) => {
                        let _ = commands.try_send(Ok(v1::AgentCommand {
                            body: Some(v1::agent_command::Body::Stop(v1::AgentStop {
                                reason_code: status.message().to_owned(),
                            })),
                        }));
                        break;
                    }
                }
            }
            hub.disconnect_agent(session).await;
        });
        Ok(Response::new(Box::pin(stream)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_market_grpc_contracts::CANONICAL_JSON_CONTENT_TYPE;
    use tokio_stream::wrappers::TcpListenerStream;

    mod replay;

    fn hub(queue: usize, replay_events: usize) -> EventHub {
        EventHub::new(
            2,
            queue,
            replay_events,
            32_768,
            4096,
            4,
            Duration::from_secs(2),
        )
        .unwrap()
    }

    fn payload(schema: &str) -> v1::CanonicalPayload {
        v1::CanonicalPayload {
            schema: schema.to_owned(),
            schema_version: 1,
            content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
            data: b"{}".to_vec(),
        }
    }

    fn hello(generation: &str) -> v1::AgentHello {
        v1::AgentHello {
            protocol_version: PROTOCOL_VERSION,
            agent_id: "agent-1".to_owned(),
            terminal_generation: generation.to_owned(),
            terminal_evidence: Some(payload("magic.tdx.terminal_evidence")),
            watchlist_revision: 0,
            watchlist_instruments: vec!["EQUITY:SH:600396".to_owned()],
            maximum_watchlist_instruments: 2,
        }
    }

    async fn connect(hub: &EventHub, generation: &str) -> u64 {
        let (commands, _receiver) = mpsc::channel(4);
        hub.connect_agent(&hello(generation), commands)
            .await
            .unwrap()
            .0
    }

    fn event(generation: &str, sequence: u64) -> v1::MarketEventEnvelope {
        v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: format!("event-{sequence}"),
            cursor: Some(v1::EventCursor {
                generation: generation.to_owned(),
                sequence,
            }),
            event_kind: "price_observation".to_owned(),
            provider: "LocalTerminal".to_owned(),
            instrument: "600396.SH".to_owned(),
            observed_at: "2026-08-13T00:00:00Z".to_owned(),
            source_at: String::new(),
            admission: v1::AdmissionState::Unadmitted as i32,
            payload: Some(payload("magic.tdx.observation")),
        }
    }

    #[tokio::test]
    async fn sequence_gap_is_rejected_without_advancing_replay() {
        let hub = hub(2, 4);
        let session = connect(&hub, "generation-a").await;
        assert_eq!(
            hub.publish(session, event("generation-a", 1))
                .await
                .unwrap(),
            1
        );
        let status = hub
            .publish(session, event("generation-a", 3))
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        let replay = hub
            .replay_after(None, &EventFilter::from_wire(None).unwrap())
            .await
            .unwrap();
        assert_eq!(replay.len(), 1);
    }

    #[tokio::test]
    async fn replay_reports_an_expired_cursor() {
        let hub = hub(2, 2);
        let session = connect(&hub, "generation-a").await;
        for sequence in 1..=3 {
            hub.publish(session, event("generation-a", sequence))
                .await
                .unwrap();
        }
        let status = hub
            .replay_after(
                Some(&v1::EventCursor {
                    generation: "generation-a".to_owned(),
                    sequence: 0,
                }),
                &EventFilter::from_wire(None).unwrap(),
            )
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::OutOfRange);

        let telemetry = hub.listener_status("status-replay".to_owned()).await;
        assert_eq!(telemetry.replay_event_count, 2);
        assert_eq!(telemetry.events_published_total, 3);
        assert_eq!(telemetry.replay_evictions_total, 1);
        assert_eq!(telemetry.agent_connections_total, 1);
        assert_eq!(telemetry.agent_disconnects_total, 0);
        assert_eq!(telemetry.replay_oldest.unwrap().sequence, 2);
    }

    #[tokio::test]
    async fn slow_subscriber_gets_resource_exhausted_and_terminates() {
        let hub = hub(1, 4);
        let session = connect(&hub, "generation-a").await;
        let mut stream = hub
            .subscribe_from(None, EventFilter::from_wire(None).unwrap())
            .await
            .unwrap();
        hub.publish(session, event("generation-a", 1))
            .await
            .unwrap();
        hub.publish(session, event("generation-a", 2))
            .await
            .unwrap();
        let status = stream.next().await.unwrap().unwrap_err();
        assert_eq!(status.code(), tonic::Code::ResourceExhausted);
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn admitted_tdx_event_requires_an_enabled_raw_family_contract() {
        let hub = hub(2, 4);
        let session = connect(&hub, "generation-a").await;
        let mut value = event("generation-a", 1);
        value.admission = v1::AdmissionState::Admitted as i32;
        let status = hub.publish(session, value).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);

        let value = v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: "event-1".to_owned(),
            cursor: Some(v1::EventCursor {
                generation: "generation-a".to_owned(),
                sequence: 1,
            }),
            event_kind: "observation".to_owned(),
            provider: "LocalTerminal".to_owned(),
            instrument: "EQUITY:SH:600396".to_owned(),
            observed_at: "2026-08-15T00:00:00Z".to_owned(),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "magic.market.monitor.observation".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data: br#"{"type":"observation","instrument":"EQUITY:SH:600396","price":"17.18","cumulative_volume":"100","price_admitted":true,"volume_admitted":true}"#.to_vec(),
            }),
        };
        assert_eq!(hub.publish(session, value).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn admitted_trading_status_event_is_accepted_and_validated() {
        let hub = hub(2, 4);
        let session = connect(&hub, "generation-a").await;
        let envelope = |data: &[u8]| v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: "event-1".to_owned(),
            cursor: Some(v1::EventCursor {
                generation: "generation-a".to_owned(),
                sequence: 1,
            }),
            event_kind: "trading_status".to_owned(),
            provider: "LocalTerminal".to_owned(),
            instrument: "EQUITY:SH:600396".to_owned(),
            observed_at: "2026-10-17T09:00:00Z".to_owned(),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "magic.market.monitor.trading_status".to_owned(),
                schema_version: 1,
                content_type: CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data: data.to_vec(),
            }),
        };
        let missing = envelope(
            br#"{"type":"trading_status","instrument":"EQUITY:SH:600396","status_admitted":true}"#,
        );
        let status = hub.publish(session, missing).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
        let valid = envelope(
            br#"{"type":"trading_status","instrument":"EQUITY:SH:600396","status_date":"2026-10-16","suspended":false,"status_admitted":true}"#,
        );
        assert_eq!(hub.publish(session, valid).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn watchlist_replacement_is_bounded_idempotent_and_dispatched() {
        let hub = hub(4, 4);
        let (commands, mut receiver) = mpsc::channel(4);
        let (_, _, pending) = hub
            .connect_agent(&hello("generation-a"), commands)
            .await
            .unwrap();
        assert!(pending.is_none());

        let unchanged = hub
            .set_watchlist(
                "watchlist-1".to_owned(),
                vec!["EQUITY:SH:600396".to_owned()],
            )
            .await
            .unwrap();
        assert_eq!(unchanged.state, "unchanged");
        assert!(receiver.try_recv().is_err());

        let desired = vec!["EQUITY:SH:600519".to_owned(), "EQUITY:SZ:000001".to_owned()];
        let restarting = hub
            .set_watchlist("watchlist-2".to_owned(), desired.clone())
            .await
            .unwrap();
        assert_eq!(restarting.state, "restarting");
        assert_eq!(restarting.desired_revision, 1);
        let command = receiver.recv().await.unwrap().unwrap();
        assert_eq!(
            command.body,
            Some(v1::agent_command::Body::ConfigureWatchlist(
                v1::AgentConfigureWatchlist {
                    revision: 1,
                    instruments: desired.clone(),
                }
            ))
        );
        let status = hub.listener_status("status-1".to_owned()).await;
        assert_eq!(status.desired_watchlist_revision, 1);
        assert_eq!(status.desired_instruments, desired);
        assert_eq!(status.applied_watchlist_revision, 0);

        let error = hub
            .set_watchlist(
                "watchlist-3".to_owned(),
                vec![
                    "EQUITY:SH:600396".to_owned(),
                    "EQUITY:SZ:000001".to_owned(),
                    "EQUITY:BJ:430001".to_owned(),
                ],
            )
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }

    fn temporary_watchlist(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("magic-watchlist-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let blocknew = root.join("T0002").join("blocknew");
        std::fs::create_dir_all(&blocknew).unwrap();
        let file = blocknew.join("zxg.blk");
        std::fs::write(&file, b"1999999\r\n").unwrap();
        file
    }

    #[test]
    fn terminal_watchlist_mirror_writes_and_is_idempotent() {
        let file = temporary_watchlist("mirror-write");
        let instruments = vec!["EQUITY:SH:600519".to_owned(), "EQUITY:SZ:000001".to_owned()];
        mirror_terminal_watchlist(&file, &instruments).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"1600519\r\n0000001\r\n");
        let backups = || {
            std::fs::read_dir(file.parent().unwrap().join("watchlist-backups"))
                .unwrap()
                .count()
        };
        assert_eq!(backups(), 1);
        mirror_terminal_watchlist(&file, &instruments).unwrap();
        assert_eq!(backups(), 1);
        let _ = std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn terminal_watchlist_mirror_rejects_unrepresentable_or_unknown_input() {
        let file = temporary_watchlist("mirror-reject");
        let error = mirror_terminal_watchlist(&file, &["EQUITY:BJ:920002".to_owned()]).unwrap_err();
        assert_eq!(error.code(), tonic::Code::FailedPrecondition);
        assert_eq!(std::fs::read(&file).unwrap(), b"1999999\r\n");

        std::fs::write(&file, b"1999999\r\nABC\r\n").unwrap();
        let error = mirror_terminal_watchlist(&file, &["EQUITY:SH:600519".to_owned()]).unwrap_err();
        assert_eq!(error.code(), tonic::Code::FailedPrecondition);
        assert_eq!(std::fs::read(&file).unwrap(), b"1999999\r\nABC\r\n");
        let _ = std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap());
    }

    #[tokio::test]
    async fn set_watchlist_mirrors_the_terminal_block_file() {
        let file = temporary_watchlist("mirror-handler");
        let hub = hub(4, 4).with_terminal_watchlist(file.clone());
        let (commands, _receiver) = mpsc::channel(4);
        hub.connect_agent(&hello("generation-mirror"), commands)
            .await
            .unwrap();

        let desired = vec!["EQUITY:SH:600519".to_owned(), "EQUITY:SZ:000001".to_owned()];
        let response = hub
            .set_watchlist("watchlist-mirror".to_owned(), desired)
            .await
            .unwrap();
        assert_eq!(response.state, "restarting");
        assert_eq!(std::fs::read(&file).unwrap(), b"1600519\r\n0000001\r\n");
        let _ = std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap());
    }

    #[tokio::test]
    async fn grpc_transport_delivers_agent_event_to_subscriber() {
        let mut hub = hub(4, 4);
        hub.agent_command_capacity = 1;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown, shutdown_receiver) = tokio::sync::oneshot::channel();
        let server_hub = hub.clone();
        let server = tokio::spawn(async move {
            tonic::transport::Server::builder()
                .add_service(
                    v1::market_event_service_server::MarketEventServiceServer::new(
                        server_hub.clone(),
                    ),
                )
                .add_service(v1::tdx_agent_service_server::TdxAgentServiceServer::new(
                    server_hub,
                ))
                .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async move {
                    let _ = shutdown_receiver.await;
                })
                .await
                .unwrap();
        });
        let endpoint = format!("http://{address}");
        let mut subscriber =
            v1::market_event_service_client::MarketEventServiceClient::connect(endpoint.clone())
                .await
                .unwrap();
        let mut events = subscriber
            .subscribe(v1::SubscribeRequest {
                context: Some(v1::RequestContext {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: "subscribe-1".to_owned(),
                }),
                filter: None,
                after: None,
            })
            .await
            .unwrap()
            .into_inner();
        let mut agent = v1::tdx_agent_service_client::TdxAgentServiceClient::connect(endpoint)
            .await
            .unwrap();
        let (messages, receiver) = mpsc::channel(2);
        messages
            .send(v1::AgentMessage {
                body: Some(v1::agent_message::Body::Hello(hello("generation-a"))),
            })
            .await
            .unwrap();
        let mut commands = agent
            .open_stream(ReceiverStream::new(receiver))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            commands.message().await.unwrap().unwrap().body,
            Some(v1::agent_command::Body::Ack(v1::AgentAck {
                terminal_generation: "generation-a".to_owned(),
                accepted_sequence: 0,
            }))
        );
        messages
            .send(v1::AgentMessage {
                body: Some(v1::agent_message::Body::Event(event("generation-a", 1))),
            })
            .await
            .unwrap();
        let delivered = events.message().await.unwrap().unwrap();
        assert_eq!(delivered.event_id, "event-1");
        let mut replay = subscriber
            .replay(replay::request(None))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(replay.message().await.unwrap(), Some(delivered));
        drop(replay);
        let mut resumed = subscriber
            .replay(replay::request(Some(1)))
            .await
            .unwrap()
            .into_inner();
        assert!(resumed.message().await.unwrap().is_none());
        drop(resumed);
        let error = subscriber
            .replay(replay::request(Some(2)))
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::FailedPrecondition);
        let acknowledgement = commands.message().await.unwrap().unwrap();
        assert!(matches!(
            acknowledgement.body,
            Some(v1::agent_command::Body::Ack(v1::AgentAck {
                accepted_sequence: 1,
                ..
            }))
        ));
        let replacement = vec!["EQUITY:SH:600519".to_owned(), "EQUITY:SZ:000001".to_owned()];
        let response = subscriber
            .set_watchlist(v1::SetWatchlistRequest {
                context: Some(v1::RequestContext {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: "watchlist-grpc-1".to_owned(),
                }),
                instruments: replacement.clone(),
            })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(response.state, "restarting");
        assert_eq!(response.instruments, replacement.clone());
        let configuration = Some(v1::agent_command::Body::ConfigureWatchlist(
            v1::AgentConfigureWatchlist {
                revision: 1,
                instruments: replacement,
            },
        ));
        assert_eq!(
            commands.message().await.unwrap().unwrap().body,
            configuration
        );
        drop(messages);
        assert!(
            tokio::time::timeout(Duration::from_secs(2), commands.message())
                .await
                .unwrap()
                .unwrap()
                .is_none()
        );
        // The replacement was not yet applied. A one-slot command queue
        // must still deliver both the resume acknowledgement and the update.
        let (messages, receiver) = mpsc::channel(1);
        messages
            .send(v1::AgentMessage {
                body: Some(v1::agent_message::Body::Hello(hello("generation-a"))),
            })
            .await
            .unwrap();
        let mut reconnect = agent
            .open_stream(ReceiverStream::new(receiver))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            reconnect.message().await.unwrap().unwrap().body,
            Some(v1::agent_command::Body::Ack(v1::AgentAck {
                terminal_generation: "generation-a".into(),
                accepted_sequence: 1,
            }))
        );
        assert_eq!(
            reconnect.message().await.unwrap().unwrap().body,
            configuration
        );
        drop(messages);
        drop(reconnect);
        drop(events);
        drop(commands);
        drop(subscriber);
        drop(agent);
        let _ = shutdown.send(());
        tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
    }

    fn local_event(event_id: &str, provider: &str) -> v1::MarketEventEnvelope {
        v1::MarketEventEnvelope {
            protocol_version: PROTOCOL_VERSION,
            event_id: event_id.to_owned(),
            cursor: Some(v1::EventCursor {
                generation: "server-internal".to_owned(),
                sequence: 0,
            }),
            event_kind: "t0_evidence_degraded".to_owned(),
            provider: provider.to_owned(),
            instrument: "600519.Shanghai".to_owned(),
            observed_at: "2026-10-14T15:35:00+08:00".to_owned(),
            source_at: String::new(),
            admission: v1::AdmissionState::Admitted as i32,
            payload: Some(v1::CanonicalPayload {
                schema: "tdx.t0_evidence_degradation.v1".to_owned(),
                schema_version: 1,
                content_type: magic_market_grpc_contracts::CANONICAL_JSON_CONTENT_TYPE.to_owned(),
                data: b"{}".to_vec(),
            }),
        }
    }

    #[tokio::test]
    async fn publish_local_uses_independent_lane_and_skips_agent_boundary() {
        let hub = EventHub::new(2, 8, 8, 32_768, 4096, 4, Duration::from_millis(40)).unwrap();
        // Server-originated events skip the agent provider boundary: even a
        // Tdx-labelled degradation notice from the server itself is trusted.
        let first = hub.publish_local(local_event("e1", "Tdx")).await.unwrap();
        assert_eq!(first, 1);

        let telemetry = hub.listener_status("status-local".to_owned()).await;
        assert_eq!(telemetry.events_published_total, 1);
        // Local events are live-only: the replay lane stays agent-pure.
        assert_eq!(telemetry.replay_event_count, 0);

        // Sequence continues monotonically in the independent local lane.
        let second = hub
            .publish_local(local_event("e2", "LocalAnalysis"))
            .await
            .unwrap();
        assert_eq!(second, 2);
        let telemetry = hub.listener_status("status-local-2".to_owned()).await;
        assert_eq!(telemetry.events_published_total, 2);
        assert_eq!(telemetry.replay_event_count, 0);
    }

    #[tokio::test]
    async fn publish_local_does_not_disturb_the_agent_sequence_lane() {
        // Production regression 2026-10-14: a server-originated degraded event
        // consumed a sequence from the agent lane, so the agent's next publish
        // failed the continuity check ("event sequence must be exactly 293")
        // and the server stopped the agent.
        let hub = hub(2, 8);
        let session = connect(&hub, "generation-a").await;
        assert_eq!(
            hub.publish(session, event("generation-a", 1))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            hub.publish(session, event("generation-a", 2))
                .await
                .unwrap(),
            2
        );

        let mut stream = hub
            .subscribe_from(None, EventFilter::from_wire(None).unwrap())
            .await
            .unwrap();
        let local_sequence = hub
            .publish_local(local_event("degraded-1", "LocalAnalysis"))
            .await
            .unwrap();
        assert_eq!(local_sequence, 1);

        // The agent lane is untouched: the next agent publish and heartbeat
        // continue exactly where the agent left off.
        assert_eq!(
            hub.publish(session, event("generation-a", 3))
                .await
                .unwrap(),
            3
        );
        assert_eq!(hub.heartbeat(session, "generation-a", 3).await.unwrap(), 3);

        // Replay stays a pure agent lane: the local notice never replays.
        let telemetry = hub.listener_status("status-local-lane".to_owned()).await;
        assert_eq!(telemetry.replay_event_count, 3);
        assert_eq!(telemetry.events_published_total, 4);

        // ...but live subscribers do receive it, under its own generation.
        let mut saw_local = false;
        while let Some(item) = stream.next().await {
            let envelope = item.unwrap();
            if envelope.event_kind == "t0_evidence_degraded" {
                let cursor = envelope.cursor.as_ref().unwrap();
                assert_eq!(cursor.generation, "server-internal");
                assert_eq!(cursor.sequence, 1);
                saw_local = true;
                break;
            }
        }
        assert!(saw_local);
    }

    #[tokio::test]
    async fn idle_agent_is_disconnected_after_the_heartbeat_deadline() {
        let hub = EventHub::new(2, 4, 4, 32_768, 4096, 4, Duration::from_millis(40)).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown, shutdown_receiver) = tokio::sync::oneshot::channel();
        let server_hub = hub.clone();
        let server = tokio::spawn(async move {
            tonic::transport::Server::builder()
                .add_service(v1::tdx_agent_service_server::TdxAgentServiceServer::new(
                    server_hub,
                ))
                .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async move {
                    let _ = shutdown_receiver.await;
                })
                .await
                .unwrap();
        });
        let endpoint = format!("http://{address}");
        let mut agent = v1::tdx_agent_service_client::TdxAgentServiceClient::connect(endpoint)
            .await
            .unwrap();
        let (messages, receiver) = mpsc::channel(2);
        messages
            .send(v1::AgentMessage {
                body: Some(v1::agent_message::Body::Hello(hello("generation-idle"))),
            })
            .await
            .unwrap();
        let mut commands = agent
            .open_stream(ReceiverStream::new(receiver))
            .await
            .unwrap()
            .into_inner();
        assert!(matches!(
            commands.message().await.unwrap().unwrap().body,
            Some(v1::agent_command::Body::Ack(_))
        ));
        assert_eq!(
            hub.listener_status("before-timeout".to_owned()).await.state,
            "agent_connected_production"
        );

        let status = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let status = hub.listener_status("after-timeout".to_owned()).await;
                if status.state == "agent_disconnected" {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("idle-agent disconnect must complete within the bounded test deadline");
        assert_eq!(status.state, "agent_disconnected");
        assert_eq!(status.agent_connections_total, 1);
        assert_eq!(status.agent_disconnects_total, 1);

        drop(messages);
        drop(commands);
        drop(agent);
        let _ = shutdown.send(());
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
    }
}

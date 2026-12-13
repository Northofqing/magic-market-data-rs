use super::*;
use std::time::Instant;
use v1::market_event_service_server::MarketEventService;

#[test]
fn filter_is_exact_order_independent_and_rejects_blank_values() {
    let mut filter = v1::EventFilter {
        instruments: vec!["other".into(), "600396.SH".into(), "other".into()],
        event_kinds: vec!["z".into(), "price_observation".into(), "a".into()],
    };
    let admitted = EventFilter::from_wire(Some(filter.clone())).unwrap();
    let mut input = event("generation-a", 1);
    assert!(admitted.matches(&input));
    input.event_kind = "Price_observation".into();
    assert!(!admitted.matches(&input));
    filter.instruments.push("  ".into());
    assert!(EventFilter::from_wire(Some(filter)).is_err());
}

#[tokio::test]
async fn failed_publication_does_not_consume_sequence_or_increment_telemetry() {
    let hub = hub(2, 2);
    let mut invalid = local_event("bad", "Tdx");
    invalid.payload = None;
    assert_eq!(
        hub.publish_local(invalid).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    assert_eq!(
        hub.publish_local(local_event("ok", "Tdx")).await.unwrap(),
        1
    );
    let session = connect(&hub, "generation-a").await;
    // Force the checked-add failure without allocating an enormous payload.
    hub.inner.lock().await.replay_bytes = usize::MAX;
    let error = hub
        .publish(session, event("generation-a", 1))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::ResourceExhausted);
    let status = hub.listener_status("atomic".into()).await;
    assert_eq!(status.events_published_total, 1);
    assert_eq!(status.latest.unwrap().sequence, 0);
    assert_eq!(status.replay_event_count, 0);
}

#[tokio::test]
async fn replay_snapshot_survives_eviction_and_filters_after_the_cursor() {
    let hub = hub(2, 3);
    let session = connect(&hub, "generation-a").await;
    for seq in 1..=8 {
        let mut input = event("generation-a", seq);
        if seq == 7 {
            input.instrument = "other".into();
        }
        hub.publish(session, input).await.unwrap();
    }
    let mut query = request(Some(5));
    query.filter = Some(v1::EventFilter {
        instruments: vec!["600396.SH".into()],
        event_kinds: vec!["price_observation".into()],
    });
    let mut stream = hub.replay(Request::new(query)).await.unwrap().into_inner();
    for seq in 9..=11 {
        hub.publish(session, event("generation-a", seq))
            .await
            .unwrap();
    }
    for seq in [6, 8] {
        assert_eq!(
            stream.next().await.unwrap().unwrap(),
            event("generation-a", seq)
        );
    }
    assert!(stream.next().await.is_none());
    let mut empty = hub
        .replay(Request::new(request(Some(11))))
        .await
        .unwrap()
        .into_inner();
    assert!(empty.next().await.is_none());
}

#[tokio::test]
async fn local_and_agent_publishers_share_structure_but_not_provider_permissions() {
    let hub = hub(2, 4);
    let session = connect(&hub, "generation-a").await;
    let mut input = event("generation-a", 1);
    input.provider = "Tdx".into();
    assert_eq!(
        hub.publish(session, input.clone())
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    hub.publish_local(input.clone()).await.unwrap();
    input.provider = "LocalTerminal".into();
    input.admission = i32::MAX;
    for malformed in [
        input,
        v1::MarketEventEnvelope {
            payload: None,
            ..event("generation-a", 1)
        },
    ] {
        assert_eq!(
            hub.publish(session, malformed.clone())
                .await
                .unwrap_err()
                .code(),
            tonic::Code::InvalidArgument
        );
        assert_eq!(
            hub.publish_local(malformed).await.unwrap_err().code(),
            tonic::Code::InvalidArgument
        );
    }
    assert_eq!(
        hub.publish(session, event("generation-a", 1))
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn reserved_generation_cannot_displace_a_replay_window() {
    let hub = hub(2, 2);
    let session = connect(&hub, "generation-a").await;
    hub.publish(session, event("generation-a", 1))
        .await
        .unwrap();
    hub.disconnect_agent(session).await;
    let (commands, _rx) = mpsc::channel(1);
    let error = hub
        .connect_agent(&hello(LOCAL_EVENT_GENERATION), commands)
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    let state = hub.listener_status("reserved".into()).await;
    assert_eq!(state.terminal_generation, "generation-a");
    assert_eq!(state.replay_event_count, 1);
    assert_eq!(state.agent_connections_total, 1);
}

#[tokio::test]
async fn applied_watchlist_changes_require_a_new_generation() {
    let hub = hub(2, 2);
    let (commands, _rx) = mpsc::channel(1);
    let (session, _, _) = hub
        .connect_agent(&hello("generation-a"), commands)
        .await
        .unwrap();
    hub.publish(session, event("generation-a", 1))
        .await
        .unwrap();
    let mut changed = hello("generation-a");
    changed.watchlist_instruments = vec!["EQUITY:SH:600519".into()];
    changed.watchlist_revision = hub
        .set_watchlist("replace".into(), changed.watchlist_instruments.clone())
        .await
        .unwrap()
        .desired_revision;
    hub.disconnect_agent(session).await;
    let (commands, _rx) = mpsc::channel(1);
    let err = hub
        .connect_agent(&changed, commands.clone())
        .await
        .unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        hub.listener_status("unchanged".into())
            .await
            .replay_event_count,
        1
    );
    changed.terminal_generation = "generation-b".into();
    let (_, seq, pending) = hub.connect_agent(&changed, commands).await.unwrap();
    assert_eq!(seq, 0);
    assert!(pending.is_none());
    assert_eq!(
        hub.listener_status("reset".into()).await.replay_event_count,
        0
    );
}

pub(super) fn request(after: Option<u64>) -> v1::ReplayRequest {
    v1::ReplayRequest {
        context: Some(v1::RequestContext {
            protocol_version: PROTOCOL_VERSION,
            request_id: "replay-test".into(),
        }),
        after: after.map(|sequence| v1::EventCursor {
            generation: "generation-a".into(),
            sequence,
        }),
        filter: None,
    }
}

// Exercise the actual service stream, including delivery and early cancellation.
// Timings are diagnostics only. CI checks content, order and exhaustion.
#[tokio::test]
async fn bounded_replay_workloads() {
    const COUNT: u64 = 4096;
    const REPLAY_BYTES: usize = 8 << 20;
    const PAYLOAD_LIMIT: usize = 4096;
    let hub = EventHub::new(
        2,
        4,
        COUNT as usize,
        REPLAY_BYTES,
        PAYLOAD_LIMIT,
        4,
        Duration::from_secs(2),
    )
    .unwrap();
    let session = connect(&hub, "generation-a").await;
    let data = format!(r#"{{"text":"{}"}}"#, "a".repeat(1013)).into_bytes();
    assert_eq!(data.len(), 1024);
    for seq in 1..=COUNT {
        let mut input = event("generation-a", seq);
        input.payload.as_mut().unwrap().data.clone_from(&data);
        hub.publish(session, input).await.unwrap();
    }
    for (name, after, take, iterations) in [
        ("full", None, COUNT, 3),
        ("cancel", None, 1, 5),
        ("tail", Some(COUNT - 1), 1, 200),
    ] {
        let start = Instant::now();
        for _ in 0..iterations {
            let mut stream = hub
                .replay(Request::new(request(after)))
                .await
                .unwrap()
                .into_inner();
            for index in 1..=take {
                let delivered = stream.next().await.unwrap().unwrap();
                assert_eq!(
                    delivered.cursor.unwrap().sequence,
                    after.unwrap_or(0) + index
                );
                assert_eq!(delivered.payload.unwrap().data, data);
            }
            if after.unwrap_or(0) + take == COUNT {
                assert!(stream.next().await.is_none());
            }
        }
        eprintln!(
            "replay {name} ns/request={}",
            start.elapsed().as_nanos() / iterations
        );
    }
}

use super::*;
use std::time::Instant;
use v1::market_event_service_server::MarketEventService;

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

fn request(after: Option<u64>) -> v1::ReplayRequest {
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
    let hub = EventHub::new(2, 4, 4096, 8 << 20, 4096, 4, Duration::from_secs(2)).unwrap();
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

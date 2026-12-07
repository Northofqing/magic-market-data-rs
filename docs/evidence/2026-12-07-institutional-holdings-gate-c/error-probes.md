# Gate C error probes

Server: local debug build from the Gate B commit plus `4cbb94f`, bound to
`10.211.55.3:50071` with mTLS and a 900 s blocking deadline. The probe reports
the gRPC status/message; the server log carries the reason stage.

## 2026-12-31 (report not published)

```
grpc_status=9 grpc_message='2026-12-31 has no disclosed holder rows' bytes=0
ts=2026-12-07T05:56:26.5117869Z level=ERROR target=grpc_server event=service_failure stage=report_not_published request_id="probe-InstitutionalHoldings" operation=institutional_holdings
ts=2026-12-07T05:56:26.5120644Z level=ERROR target=grpc_server event=query_failure stage=report_not_published request_id="probe-InstitutionalHoldings" operation=institutional_holdings code=FailedPrecondition provider="<empty>"
```

`FAILED_PRECONDITION` (9), `retryable=true` on the wire error detail.

## limit=1001

```
grpc_status=3 grpc_message='institutional holdings limit must be at most 1000' bytes=0
```

`INVALID_ARGUMENT` (3).

## empty holder_types

```
grpc_status=3 grpc_message='invalid request: institutional holdings holder_types must not be empty' bytes=0
```

`INVALID_ARGUMENT` (3).

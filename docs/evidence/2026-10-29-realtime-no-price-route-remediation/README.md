# 2026-11-14 RealtimeQuotes 缺价归属 Gate C 证据

范围：`docs/integrations/2026-10-29-realtime-no-price-route-contract-gate-a-design.md`
与 `docs/superpowers/plans/2026-10-29-audit-remediation.md` 的 Task 1–6。
本批未部署；Task 7（构建、bundle、Mac 联调、切换）未获授权。

## 1. RED → GREEN

| 行为 | RED 证据 | GREEN 证据 |
| --- | --- | --- |
| 快速缺价臂不得中止慢成功臂 | `fast_no_price_does_not_preempt_slow_success` 失败：`Internal("provider attempt state is outside the closed contract")` | 同一测试通过；`magic-market-service --lib` 23/23 |
| 每个 attempt 只带自己的缺价名单 | 两个新测试失败：attempt 名单为 `[]`，期望 `["600519"]` / `["000016"]` | `realtime_route_errors` 3/3 通过 |
| wire 每 attempt 名单 + 顶层为空 | `route_failure_reports_no_price_instruments_per_provider` 失败：`detail.instruments` 非空 | 同一测试通过；grpc-server 40 passed, 1 ignored |
| example 全目标编译 | `correlated_query_probe` E0063 missing field `instruments` | example 5/5 通过 |

## 2. 合同与描述符

- `ProviderAttemptDetail.instruments = 7`（`repeated string`）；`ErrorDetail.instruments = 12`
  改为仅单 Provider 使用。
- `ProviderRouteFailure` 顶层 `instruments` 与 `no_price_lists` 已删除；route 顶层固定为空。
- 新 descriptor SHA-256：`3ee2cd2df741c1a19ce3dadf86f851a3b766016bf2f8f0ecf4d421afb00548f3`
  （旧：`baca4ddb35c2be3456554fa9491e2cd52e319302a3bd6291f710766f22be5119`）。
- 未生成 client bundle；Mac 旧 bundle 与新 descriptor 不匹配，部署前必须重建并完成正负例联调。

## 3. 依赖修复（RustSec）

| crate | 旧 | 新 |
| --- | --- | --- |
| calamine | 0.36.1 | 0.38.0 |
| zip | 8.6.0 | 9.4.1 |
| rustls | 0.23.45 | 0.23.46 |
| rustls-webpki | 0.103.15 | 0.103.16 |
| webpki-roots | 1.0.9 | 1.0.10 |
| webpki-root-certs | 1.0.9 | 1.0.10 |
| pulldown-cmark | 0.13.4 | 0.13.6 |
| tokio | 1.52.3 | 1.54.1 |
| rustix | 1.1.4 | 1.1.6 |

`cargo audit`：exit 0，2 个 allowed warnings（tokio/rustix 的 unsound 公告仍在允许列表）。
`cargo deny check`：exit 0（advisories/bans/licenses/sources 全 ok）。
PBC Excel 解析路径在 calamine 0.38 下 `magic-pbc-rs` 3/3 通过。

## 4. 门禁

| 命令 | 结果 |
| --- | --- |
| `cargo test --workspace --all-targets --all-features --locked --offline --no-fail-fast` | exit 0，268 个 test-result 段，无失败 |
| `cargo test --workspace --all-features --doc --locked --offline` | exit 0，37 段 |
| `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings` | exit 0，0 warning |
| `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --all-features --no-deps` | exit 0 |
| `py -3 tools/compliance/check_admissions.py` | passed，77 capabilities |
| 其余四个 compliance checker | passed |
| `python3 -m unittest`（coverage/bench/compliance） | OK |
| `bash tools/docs/check_links.sh` | exit 0 |
| `git diff --check` | exit 0 |
| `cargo audit` | exit 0（2 allowed warnings） |
| `cargo deny check` | exit 0 |

`tools/release/preflight.sh` 使用临时 `CARGO_TARGET_DIR` 从零重建，本会话未执行；
其等效的 check/test/clippy/doc/doc-test/links/compliance 步骤已在共享 target 下逐项执行。
coverage 证据按 `MAGIC_COVERAGE_JSON` 规则 deferred。

## 5. 未完成 / 边界

- 未部署：新 `contract_sha256` 要求新 bundle 与 Mac 正负例；Task 7 未授权。
- 未跑真实缺价负例：需要部署后的 live 探针和当时上游缺价样本。
- 本地 TQ 五档、ETF Fund 身份、其他未决项不在本批范围。

## 6. 变更文件

- `crates/magic-market-service/src/lib.rs`、`tests/realtime_route_errors.rs`
- `crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto`
- `crates/magic-market-grpc-server/src/app.rs`
- `crates/magic-market-composition/src/grpc_production.rs`
- `crates/magic-market-grpc-contracts/examples/correlated_query_probe.rs`
- `docs/business_rules.md`、`docs/integrations/grpc-external-api.md`
- `Cargo.toml`、`Cargo.lock`、`crates/magic-market-transport/Cargo.toml`

## 部署与 bundle（2026-11-24）

- 修复随 `4cdf874` 部署，当前线上身份 `8c8201a`。
- client bundle `2026-11-24.1` 已交付：source `a8293fa` / deployment `8c8201a` /
  contract `3ee2cd2d` / binary `3e527b3e`。
- Mac 正负例验收仍待 Mac 侧执行。

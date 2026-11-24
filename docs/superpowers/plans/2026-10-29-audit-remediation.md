# Audit Remediation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 修复 RealtimeQuotes 缺价路由错误，让每个 Provider 只报告自己的缺价名单，同时恢复全目标测试、依赖安全门禁和可验证交付。

**Architecture:** 先以 Gate A 固定“按 attempt 归属”的合同，再在 service 的现有错误转换点一次写入名单，由类型流转到 gRPC；不在 app 合并、补算或重复校验。example 与依赖升级独立处理，最后统一门禁和发布。

**Tech Stack:** Rust workspace、tonic/prost、Cargo.lock、Python h2 有界探针、Git Bash 门禁脚本。

**Spec:** `target/audit-20261029-deep/REPORT.md` §4–§9；Task 1 的 Gate A 文档记录用户已选择的“谁缺报谁”语义。

## Global Constraints

- 遵守 Gates A–D；本计划不授权 push、部署或生产重启。
- 严格 RED→GREEN；类型/proto 为编译所需的最小 scaffold 不算行为修复，行为必须先有运行后的预期失败。
- 防过度防御：只修已复现或同一路径上的确定反例；低概率新增防御须先讲清概率并获用户确认。
- 外部数据只在边界校验一次，内部靠类型流转；service 负责归属，app 只映射，不做第二次判断。
- 单次逻辑就近内联；不新增生产 helper、包装错误或提前抽象，测试 helper 仅在多处复用时保留。
- 非必要不用 try/catch；优先在现有函数内完成最小修改。
- 不新增 op、Provider、admission、HTTP endpoint 或下游 path dependency；不做无关重构。
- 不新增 RustSec ignore；无法升级的依赖保留阻断，不伪造绿色门禁。
- 不 `git add -A`；排除 `.agent-state/`、审计 target 输出和既有 `tools/ops/tdx_day_manifest.py`。

## Review Focus

- 已实测的快速缺价/慢成功竞速：成功不得被提前 Internal；Task 2 覆盖，不扩展理论并发矩阵。
- 两个 Provider 缺不同代码：每个 attempt 只带自己的名单，顺序与 Provider 归属不丢；Task 3 覆盖。
- 一个 Provider 缺价、另一个非缺价失败：只有缺价 attempt 有名单，另一个为空；Task 3 覆盖。
- 顶层不再合并名单：route 的旧 `ErrorDetail.instruments` 为空，单 Provider 行为不变；Task 3 wire 测试覆盖。
- calamine/zip 升级不得改变 PBC Excel 解析；Task 5 覆盖。

---

### Task 1: Gate A 固定“谁缺报谁”合同

**Files:**
- Create: `docs/integrations/2026-10-29-realtime-no-price-route-contract-gate-a-design.md`
- Reference: `docs/integrations/2026-10-22-error-detail-instruments-gate-a-design.md`
- Reference: `target/audit-20261029-deep/REPORT.md`

**Interfaces:**
- Consumes: BR-065、BR-074、现有 proto、审计反例和用户决策。
- Produces: 按 ProviderAttemptDetail 归属的新合同；废弃 D1a“只报最终臂”。

- [x] **Step 1: 写 Gate A 设计并复核行号**

记录用户选择的语义：

1. 单 Provider 缺价继续使用顶层 `ErrorDetail.instruments`。
2. 多 Provider route 的每个 `ProviderAttemptDetail` 新增自己的 `instruments`；谁缺价，名单就挂在谁的 attempt 下。
3. route 顶层 instruments 为空，不合并、不去重、不用最终臂代表全部。
4. 顶层 reason 仍为 provider_route_exhausted/stopped，attempts 保留真实顺序和其它错误原因。

明确这是 additive proto 字段 + 语义修正，需要新 descriptor/client bundle 和 Mac 读取适配；旧 Gate A 作为历史保留，由新设计澄清冲突。

- [x] **Step 2: 提交设计**

```bash
git add docs/integrations/2026-10-29-realtime-no-price-route-contract-gate-a-design.md
git commit -m "docs(integrations): assign no-price details to each provider"
```

### Task 2: 让 no_last_traded_price 成为合法闭合 attempt

**Files:**
- Create: `crates/magic-market-service/tests/realtime_route_errors.rs`
- Modify: `crates/magic-market-service/src/lib.rs:734-743`

**Interfaces:**
- Consumes: 公共 OperationRegistry 和真实 handler。
- Produces: no_last_traded_price 可作为合法 rejected attempt，不再触发内部闭合错误。

概率依据：同一 000016 未钉源请求已实测一次 gRPC 13、随后一次 gRPC 0；保留该竞速回归，不增加未观察到的并发组合。

- [x] **Step 1: 写真实路由 RED 测试**

`fast_no_price_does_not_preempt_slow_success`：Sina 立即返回 NoLastTradedPrice，Tdx 以有界同步后返回完整成功结果；断言最终成功来自 Tdx，不是 Internal。

- [x] **Step 2: 验证 RED**

Run: `cargo test -p magic-market-service --test realtime_route_errors --locked --offline`

Expected: 测试编译并运行，因 `provider attempt state is outside the closed contract` 断言失败；保存原始输出。

- [x] **Step 3: 最小实现**

只在现有 rejected 闭合允许表加入 `no_last_traded_price`，保持 `retryable=false`、`terminal=false`；不抽 helper，不改路由顺序。

- [x] **Step 4: 验证 GREEN 并提交**

重跑 integration test 和 `cargo test -p magic-market-service --lib --locked --offline`，通过后提交：

```bash
git add crates/magic-market-service/src/lib.rs crates/magic-market-service/tests/realtime_route_errors.rs
git commit -m "fix(service): accept no-price attempts in quote routes"
```

### Task 3: 每个 attempt 携带自己的缺价名单并更新 wire

**Files:**
- Modify: `crates/magic-market-service/src/lib.rs:556-582,734-958,1006-1014`
- Modify: `crates/magic-market-service/tests/realtime_route_errors.rs`
- Modify: `crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto:174-198`
- Modify: `crates/magic-market-grpc-server/src/app.rs` route 分支、attempt 映射及相关测试
- Modify: `docs/business_rules.md` BR-065/BR-074
- Modify: `docs/integrations/grpc-external-api.md` ErrorDetail 示例和字段说明

**Interfaces:**
- Service: ProviderAttempt 新增私有 instruments 和必要只读 accessor；在现有 provider_attempt_from_error 边界一次写入。
- Proto: `ProviderAttemptDetail.repeated string instruments = 7`。
- Route: 删除内部 ProviderRouteFailure 顶层 instruments 和 no_price_lists 平行数组；单 Provider ProviderFailure 不变。
- gRPC: 一对一映射 attempt.instruments；不合并、不重新判断。

- [x] **Step 1: 加最小 service 类型 scaffold**

给 ProviderAttempt 增加默认为空的名单字段和只读 accessor，先不改变行为，确保现有代码编译。不得新增 setter 或额外转换 helper。

- [x] **Step 2: 写 service 归属 RED 测试**

在同一真实 registry 测试中覆盖两个场景：

- Sina 缺 `600519`、Tencent 缺 `000016`：attempt[0] 只含 600519，attempt[1] 只含 000016。
- Sina 缺 `600519`、Tencent unavailable：Sina attempt 含 600519，Tencent attempt 为空。

Run: `cargo test -p magic-market-service --test realtime_route_errors --locked --offline`
Expected: 测试编译运行后，因名单仍为空而失败。

- [x] **Step 3: 在现有转换点一次写入**

让 provider_attempt_from_error 接收当前臂的 instruments；只有当前错误是 NoLastTradedPrice 时存入该 attempt，其它错误为空。不要遍历历史 attempts 补算，不新增辅助函数。重跑 service tests 至 GREEN。

- [x] **Step 4: 加 proto scaffold，再写 wire RED**

在 ProviderAttemptDetail 增加字段 7，并先让 app 映射为空列表以完成生成代码的编译适配。写 wire 测试：两个缺价 attempt 分别解出各自名单，route 顶层 instruments 为空，单 Provider 旧字段不变。

Run: `cargo test -p magic-market-grpc-server route_failure --locked --offline`
Expected: per-attempt 名单断言失败，实际仍为空。

- [x] **Step 5: 完成一对一映射并删除旧 route 平行状态**

app 直接复制 `attempt.instruments()`。删除 ProviderRouteFailure 顶层 instruments、route 的 no_price_lists 及最终臂选择逻辑，route 顶层 wire instruments 固定为空。更新所有因此受影响的合法 fixture；不增加 app 对非法内部状态的防御测试。

重跑 service integration、service lib 和 grpc-server tests，全部通过后保存输出。

- [x] **Step 6: 同步规范、描述符与示例**

更新 BR、proto 注释和外部文档，示例明确展示每个 Provider 的名单及空顶层列表。生成 descriptor，记录 SHA-256；运行 `bash tools/docs/check_links.sh`。

- [x] **Step 7: 提交**

```bash
git add crates/magic-market-service/src/lib.rs crates/magic-market-service/tests/realtime_route_errors.rs crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto crates/magic-market-grpc-server/src/app.rs docs/business_rules.md docs/integrations/grpc-external-api.md
git commit -m "fix(grpc): report no-price instruments per provider attempt"
```

### Task 4: 恢复 correlated_query_probe 的全目标编译

**Files:**
- Modify: `crates/magic-market-grpc-contracts/examples/correlated_query_probe.rs:499-511` 及新字段需要的实际 fixture

**Interfaces:**
- Consumes: 当前生成的 ErrorDetail/ProviderAttemptDetail。
- Produces: example 可编译，生产二进制不变。

- [x] **Step 1: 保留编译 RED**

Run: `cargo test -p magic-market-grpc-contracts --example correlated_query_probe --locked --offline`
Expected: 当前基线 E0063；若 Task 3 已改变具体缺失字段，以真实编译输出为准。

- [x] **Step 2: 最小修复并验证**

仅在测试 fixture 补合同要求的空字段。重跑 example，再跑 `cargo test --workspace --all-targets --locked --offline`；两者必须退出 0。

- [x] **Step 3: 提交**

```bash
git add crates/magic-market-grpc-contracts/examples/correlated_query_probe.rs
git commit -m "fix(contracts): update correlated probe error fixture"
```

### Task 5: 最小升级依赖并验证实际解析路径

**Files:**
- Modify: `Cargo.lock`
- Modify only if upstream constraints require: 相关确切 Cargo.toml

**Interfaces:**
- Consumes: 审计保存的 cargo audit/deny/tree 原始输出。
- Produces: 无已知受影响版本的锁文件，或明确未解决阻断。

- [x] **Step 1: 记录基线并做最小升级**

保存升级前 audit/deny/tree。定向升级至至少 rustls 0.23.46、rustls-webpki 0.103.16、webpki roots 1.0.10、pulldown-cmark 0.13.5、zip 9.0.0；zip 若受 calamine 约束，只升级实际需要的兼容 calamine，记录解析版本。

- [x] **Step 2: 验证安全和功能**

Run: `cargo audit`
Run: `cargo deny check`
Run: `cargo test -p magic-pbc-rs --locked --offline`
Run: `cargo test -p magic-market-grpc-contracts --locked --offline`

Expected: 全部退出 0；仍有 advisory 就保留失败并停止发布。仅在已有 admitted 官方样本时做一条有界 PBC 正例，否则记录 Gate C 缺口。

- [x] **Step 3: 提交**

```bash
git add Cargo.lock
git commit -m "fix(deps): remediate RustSec findings"
```

若实际修改 manifest，提交前逐个 `git add <确切路径>` 并纳入同一提交。

### Task 6: 完整门禁、证据与提交后复核

**Files:**
- Create: `docs/evidence/2026-10-29-realtime-no-price-route-remediation/README.md`
- Create only from real outputs: 同目录 probe/log receipts

- [x] **Step 1: 格式化并显式 stage**

运行 `cargo fmt --all`/check；显式 stage 新增测试和证据后再跑 compliance，排除 scratch 和无关 untracked。

- [x] **Step 2: 运行完整门禁**

```bash
cargo test --workspace --all-targets --all-features --locked --offline
cargo test --workspace --all-features --doc --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
bash tools/compliance/check.sh
bash tools/docs/check_links.sh
cargo audit
cargo deny check
```

保存每个真实退出码和原始输出；不得用缩小测试范围替代全目标结论。

- [x] **Step 3: 执行 preflight**

按 docs/DEPLOYMENT.md 运行。此主机没有 python3：在 scratch 创建只含 `exec python "$@"` 的 python3 shim 并 prepend PATH。缺少 MAGIC_COVERAGE_JSON 时如实记录 coverage deferred。

- [x] **Step 4: 写 Gate C 证据并检查 residue**

记录 RED→GREEN、测试计数、依赖前后、descriptor hash、live 缺口。提交证据后检查 status、cached diff、secret scan 和提交 stat，只保留明确排除项。

### Task 7: 统一发布、Mac 适配与部署（单独授权）

**Files:**
- Modify after deploy only: README.md deployment record
- Create: versioned client bundle 和 identity RESPONSE doc

- [x] **Step 1: 构建和 staged 验证**

从干净提交运行 `bash tools/release/package.sh`，使用字面 40-hex MAGIC_MARKET_SOURCE_REVISION，必要时 touch app.rs 防身份缓存。核对完整运行包 exe/descriptor hash，在 scratch 端口或等效 staged 环境证明新行为。

- [x] **Step 2: 生成强制 bundle 并准备 Mac 适配**

proto 描述符已变化，必须生成新 bundle。RESPONSE 明确：route 改为读取每个 provider_attempts[i].instruments，顶层 route instruments 不再使用；单 Provider 不变。Mac 适配与正负例是联调验收项，不把旧客户端结果冒充新合同证明。

- [x] **Step 3: 获得明确部署授权后切换**

按 keepalive stop/swap/start 原子流程，保留 bin.backup-<old-binary-hex8>；本计划不构成部署授权。

- [ ] **Step 4: 部署后验收并记录回滚**

GetHealth 四字段匹配；执行一个正例和一个当时上游确认的缺价负例。安全解码 ErrorDetail，验证谁缺报谁、route 顶层为空、不再出现 attempt 闭合 Internal。更新 RESPONSE/README，写明身份、探针、backup 和 stop→swap→start 回滚方法。

## 明确不做

- 不把 forming daily bar 当缺陷修；final-only 日线另立合同。
- 不在本批重设计 blocking cancellation。
- 不改 I2/I6 已获支持的准入和 TDX 边界，不做全面架构重构。
- 不增加 app 二次防御、生产 helper、包装错误、理论并发矩阵或非必要 try/catch。
- 不用 RustSec ignore、降低测试范围或修改历史证据制造“通过”。
- 不把 example-only 修复单独部署；功能和依赖合并为一次受控发布。


## 实施状态（2026-11-14）

- Task 1–5、Task 6.1/6.2/6.4 完成；证据见 `docs/evidence/2026-10-29-realtime-no-price-route-remediation/README.md`。
- Task 6.3 `tools/release/preflight.sh` 未执行（临时 target 从零重建）；等效的 check/test/clippy/doc/doc-test/links/compliance 已逐项通过，coverage 按规则 deferred。
- Task 7 未授权：未构建、未生成 bundle、未部署、未做 Mac 联调。

### 2026-11-24 更新

- Task 6 Step 4证据已提交；勾选已补。
- Task 7 Step 1-3 完成（package.sh 未运行，按等效 staged 验证记录）：no-price 修复随 `4cdf874` 部署，当前线上为 `8c8201a`；
  client bundle `2026-11-24.1` 已交付（source `a8293fa` / deployment `8c8201a` / contract `3ee2cd2d`）。
- Task 7 Step 4 的 Mac 正负例验收仍待 Mac 侧执行；不把旧客户端结果当新合同证明。


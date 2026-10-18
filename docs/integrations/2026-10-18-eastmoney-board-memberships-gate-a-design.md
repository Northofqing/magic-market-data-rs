# Gate A 设计：东财板块归属（BoardMemberships 第二来源）

状态：已拍板（2026-10-18 操作方选择 D3；按推荐实现）
问题 op：**不新增 op**；`BoardMemberships` 增加 Eastmoney provider。

## 1 问题

D1/D2 的板块强度来自 `BoardFlows`（东财 BK 板块），而 `BoardMemberships` 只有通达信
`tdx:<file>:<name>` 身份。Mac 用本地 `stock_concepts` 做名称匹配，9 只票 5 只匹配不上。
BR-026 只定义 TDX 身份，没有东财来源；BR-014 也只覆盖 TDX 板块文件。

## 2 现状核实

- `BoardFlows` 已实现东财 `m:90+t:1/2/3` + `fid=f62/f3`（`crates/magic-eastmoney-rs/src/board_flow.rs:24-40`）。
- `BoardMemberships` 只注册 Tdx（`grpc_production.rs:2752-2771`，`BOARD_MEMBERSHIPS_ADMITTED=true`）。
- 东财个股页 `stock/get` 直接给出 `f127/f129/f128` 三组板块名（实测 600519/000338/600396），
  名称与 `BoardFlows` 的 `f14` 同源、可精确 join。

## 3 拟议变更

- 在东财 provider 新增 `BoardMembershipProvider` 实现：每只票一次 `stock/get`，产出
  `eastmoney:industry:<name>` / `eastmoney:concept:<name>` / `eastmoney:region:<name>`。
- 注册为 `BoardMemberships` 的第二个 provider，**必须** `preferred_provider=Eastmoney` 选择；
  空值仍走 Tdx，行为不变。
- 边界：1..=50 只沪深 A 股；北交所未验证；`-` 跳过；空归属失败；`source_at` 缺失；
  不做 BK 码、不做成分列表、不做历史。
- 规则：新增 BR-073；BR-026 末尾注明仅约束 Tdx。
- 台账：`BOARD_MEMBERSHIPS_EASTMONEY_ADMITTED` + admissions.tsv 行。

## 4 影响面

| 面 | 影响 |
|---|---|
| proto / 合同 | 无；`contract_sha256` 不变。但重建二进制会改 `binary_sha256` → **Mac 仍需重钉一次**（与合同变更无关，见 2026-10-15 东财新闻 host 设计的部署连带说明） |
| 运行时 | 新增一条 handler 注册；默认 provider 仍是 Tdx |
| 依赖 | 复用已 allowlist 的 `push2.eastmoney.com` 与现有 ureq 栈 |
| 文档 | eastmoney-web.md、grpc-external-api.md、BR-073、台账 |
| 客户端 | Mac 传 `preferred_provider=Eastmoney` 才走新路由 |

## 5 决策

- D1 形态：用 `BoardMemberships`（票→板块），不做 `BoardConstituents`（板块→成分）。
  理由：Mac 只需要 9 只票的归属；成分全量要 175 次分页，且仍要解决命名。
- D2 身份：名称型 `eastmoney:<category>:<name>`，与 TDX 同构，不引入 BK 码。
- D3 上限：1..=50；北交所显式 Unsupported。
- D4 时间：`source_at` 缺失（个股页无单一原子源时刻），不把本地时间冒充源时间。

## 6 未验证项

- 北交所 secid（`0.920xxx`）未验证，已显式拒绝。
- 东财个股页板块名与 `BoardFlows` 全量名称的覆盖率只抽了 3 只票；若出现单边缺失，
  Mac 侧应显式记为未覆盖，不得回退到模糊匹配。

## 7 拆分

1. provider + 单测（已完成）；
2. composition 第二条 handler（已完成）；
3. BR-073 + 台账 + 文档（本批）；
4. Gate C：2 live + 3 serial（已完成，证据见 eastmoney-board-memberships.md）；
5. 部署：重建二进制 + 手动 cutover；`binary_sha256` 变化 → bundle 重生成 + Mac 重钉（合同不变只是不需要重建 proto/bundle 合同文件，不等于不用重钉）。

## 8 拍板记录

2026-10-18：操作方选择 D3 路线（东财板块路由），按上述推荐实现。

## 9 部署记录（2026-10-18）

- 构建 revision：`e2319f56357e8ce86e9eed9be2acf234dc5f9461`（`MAGIC_MARKET_SOURCE_REVISION` 同值）。
- 部署后 GetHealth：`0.2.0` / `e2319f56357e8ce86e9eed9be2acf234dc5f9461` /
  `dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/
  `bdcada24b8d266ca62bab154ea27231e932f943c82f4351f3be6d1ccf2c29769`（新二进制）。
- 数据探针：`BoardMemberships(preferred_provider=Eastmoney)` 对 600519/000338/600396
  返回 `eastmoney:industry|concept|region` 记录，`provider=Eastmoney`、`source_at=null`。
- 切换：`stop.ps1` → `bin` → `bin.backup-0fa12108` → `bin.new` → `bin` → `start.ps1`；
  新 listener PID 5036，三个进程均在。
- 回滚：`stop.ps1` → `bin` 与 `bin.backup-0fa12108` 互换 → `start.ps1`。
- 身份变化：`binary_sha256` 由 `0fa12108…` 变为 `bdcada24…`；`contract_sha256` 不变，
  但客户端仍按 `binary_sha256` 钉定，需重钉。

# Gate A 设计：InstitutionalHoldings（社保/基本养老/养老金产品十大流通股东）

状态：待批准（决策点见 §6，按编号拍板后进入 Gate B）

问题 op：拟新增 1 个 provider-backed op（建议 Operation **68**；编号随拍板，不预占）。不改任何既有 op 的请求/记录 schema；唯一 proto 变更为新增 RPC 与其枚举值。来源复用已准入的东财 provider 与既有 allowlist 主机，不新增 host、不新增 HTTP 依赖。

---

## 1. 问题与依据

- 来单：`grpc_handoffs/2026-12-07-windows-institutional-holdings-handoff.md`（Mac 侧）与同名 `-gatea.md`（Mac 草案）。
- 目标：按报告期返回社保基金、基本养老保险基金、养老金产品在上市公司前十大流通股东中的持仓行，带披露日、来源 URL、原始响应 sha256，供 Mac 侧盘后 PIT 与飞书推送。
- 现状：ExternalV1 只有 `HolderCounts`（股东户数），没有持有人名称/持股数；Mac 不能直连东财形成第二采集路径。
- 本次已按用户 2026-12-07 的“按建议”拍板锁定四项：`holder_type` 采用服务端规则；PIT 主键含 `rank`；原始字节不随 gRPC 返回，只给 `raw_sha256 + source_url + 服务端留档`；Gate C 以冻结原始行对照，不用口径不明的 598/154 聚合数。

## 2. 现状核实（2026-12-07：实测 / 静态）

### 2.1 合同现状（静态）

- `HolderCount` 只有 `instrument / report_date / holders / holder_change / change_ratio / average_shares_per_holder / evidence`，没有持有人名与持股数：`crates/magic-market-core/src/capital.rs:92-100`。
- `HolderCounts` trait 只返回户数：`crates/magic-market-core/src/capital.rs:894-901`；东财实现：`crates/magic-eastmoney-rs/src/capital.rs:58-`。
- Proto 当前枚举到 `OPERATION_QUALIFIED_TRADING_FACTS = 67`：`crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto:73`；`HolderCounts` RPC 在 `:365`。
- `READ_OPERATIONS` 长度断言 67：`crates/magic-market-grpc-contracts/src/lib.rs:272`；composition 已准入 op 数断言 65：`crates/magic-market-composition/tests/internal/grpc_production_tests.rs:1102`。
- 文档计数：`docs/integrations/grpc-external-api.md:8`（67 个只读 RPC）、`:12`（67 登记 / 65 handler-backed）、`:507`、`:514`。
- 现有 `HolderCounts` 注册：`crates/magic-market-composition/src/grpc_production.rs:3125-3130`。

### 2.2 东财来源（实测）

来源：`RPT_F10_EH_FREEHOLDERS`，主机 `datacenter-web.eastmoney.com`（已在 allowlist：`crates/magic-eastmoney-rs/src/transport.rs:12`），路径 `/api/data/v1/get`（与 `crates/magic-eastmoney-rs/src/datacenter_api.rs:5` 同族），`source=HSF10&client=PC`。

2026-09-30 实测：

| 项 | 结果 |
| --- | --- |
| 全市场 count | 56,559 行（含 B 股；未加类型过滤） |
| `HOLDER_TYPE="全国社保基金"` | 761 行（含 15 行 B 股；A 股口径 746 行/598 只） |
| `HOLDER_TYPE="基本养老基金"` | 192 行（含 2 行 B 股；A 股口径 190 行/175 只） |
| 名称含“养老金产品” | 138 行/127 只（类型：其它 91 / 其他理财产品 38 / 企业年金 9） |
| `pageSize` 上限 | 2,500（`pageSize=5000` 只回 2,500 行） |
| 1 rps 稳定性 | 10 次同查询 10/10 成功、`count=761` 稳定 |
| 历史深度 | 2021-12-31 社保 617 行、基本养老 144 行；2017-12-31 社保 724 行 |

### 2.3 分页与完整性（实测）

- 旧方案（按 `END_DATE` 全市场 `pageNumber` 翻页）不可用：
  - `pageSize=2500`、23 页；第 1 页最后一行与第 2 页第一行都是 `000761.SZ`，两页重叠 2 行；23 页共 39 条跨页重复。
  - 与 150 个 100 代码区间的完整扫描相比，全市场翻页结果集合差 573 行（多）/546 行（少）；其中 531 行是 `SHARES_TYPE="A股"` 泄漏的 B 股，其余差异来自页偏移/重复，不是边界级误差。
  - 同一页重复请求稳定，但页间 tie 顺序随页偏移变化。
- 可用方案：`SECUCODE>=` / `SECUCODE<=` 范围过滤（双引号）可用。按 100 代码一段分块，每段 count 远低于 2,500，单页取全，无 `pageNumber` 偏移：
  - 2026Q3 实测 150 个 A 股区间（000/001/002/003、300/301、600-605、688/689、920）共 55,729 行，去重后 55,729，无跨页重复；302xxx 另有 10 行。
  - 空区间返回 `success=false, message="返回数据为空"`；非空区间 `count == len(rows)`。完整性必须用 sentinel 总量交叉校验，不能把空响应当 0 行直接吞掉。
- 类型桶不能作为唯一完整性来源：`HOLDER_TYPE="其它"` 全市场 11,731 行；`HOLDER_TYPE="其它" + HOLDER_RANK=1` 有 2,691 行，超过 2,500，第 2 页查询返回 0 行。养老金产品无稳定类型字段，必须全市场覆盖后按名称过滤。

### 2.4 字段语义（实测）

- `rank`：2026Q3 有 23 行 `HOLDER_RANK` 为 11..20（13 只票）；必须过滤到 1..10。
- PIT 键：`(instrument, report_date, holder_name)` 不唯一。`002269.SZ` 的“陈汉杰”同报告期出现在 rank 7（8,035,900 股）和 rank 9（4,644,000 股）；全市场同 `(SECUCODE, HOLDER_NAME)` 多行 42 组。`HOLDER_CODE` 对个人股东为 null（002269 10 行中 7 行 null），`MXID` 对上述两行相同，不能当行 ID。
- 披露日：来源同时有 `NOTICE_DATE`（公司公告日）与 `UPDATE_DATE`（数据商更新日）。2026Q3 全市场 55,741 行中 20 行不同（如 000722.SZ NOTICE 2026-10-27 / UPDATE 2026-10-28；688338.SH NOTICE 2026-10-28 / UPDATE 2026-11-03）。`update_date` 取 `NOTICE_DATE`，`source_at` 取 `UPDATE_DATE 00:00:00+08:00`。
- `free_float_ratio`：来源 `FREE_HOLDNUM_RATIO` 2026Q3 全量非空，单位百分数（例 1.693925852043 = 1.69%），转 decimal 除以 100。样本中与 `HOLD_RATIO` 相同；严格流通口径待用含限售股样本在 Gate C 再证。
- `SHARES_TYPE="A股"` 不可靠：2026Q3 该过滤仍返回 531 行 B 股（200/201/900 段）。必须用代码区间显式排除 B 股。
- 空/未披露：`2026-12-31` 与 `2026-09-29` 都返回 `success=false, message="返回数据为空"`；`2026-09-30` 有数据。Provider 必须先查该 `END_DATE` 的全市场 count：count=0 → `report_not_published`；count>0 但过滤为空 → 合法空结果。

### 2.5 主机与传输（静态）

- `datacenter-web.eastmoney.com` 在 `ALLOWED_HOSTS`：`crates/magic-eastmoney-rs/src/transport.rs:12`；路径 `/api/data/v1/get` 已是现有 datacenter 族。无需新增 host，也不改 `http-transports.tsv` 的 host 集。
- 1 rps、单请求 15s 超时；2026-12-07 快速轮询曾出现一次瞬时空，1.1s 间隔 10/10 稳定。Provider 固定 1 rps，空响应重试一次并做 sentinel 校验。

## 3. 拟议变更（拍板后实施）

### 3.1 合同面

- proto：新增 RPC（建议 `InstitutionalHoldings`）+ 枚举值（建议 `OPERATION_INSTITUTIONAL_HOLDINGS = 68`；编号随拍板）。
- `READ_OPERATIONS` +1（长度断言 67→68）。
- `Operation::InstitutionalHoldings` +1（`define_operations!`）；`app.rs` 两处：`implement_query_service!` 方法列表 + `grpc_operation()` 映射。
- 请求 schema：`magic.market.institutional_holdings.request` @ v1。
- 记录 schema：**单数** `magic.market.institutional_holding` @ v1（与 `holder_count`、`board_membership` 等仓库先例一致；Mac 草案的复数名需在适配层改一处）。
- 文档计数：`grpc-external-api.md` 67→68 RPC、65→66 handler-backed（四处），op 表与 schema 表同步；新增合同文档 `docs/integrations/grpc-institutional-holdings.md`。
- bundle：`tools/docs/build_client_bundle.ps1:136-137` 的 `$rpcCount` 67→68（检查与 throw 文案两处）；新合同文档按 `references/op-addition-surface.md` 的四处 touch-point 加入。

### 3.2 请求

```json
{
  "report_date": "2026-09-30",
  "holder_types": ["social", "basic_pension", "pension_product"],
  "cursor": null,
  "limit": 500
}
```

边界：

- `report_date` 只接受季度末 `YYYY-03-31/06-30/09-30/12-31`；早于 2017-12-31 或晚于最近已完成季度 → `InvalidRequest`；该季度未披露 → `report_not_published`。
- `holder_types` 非空、唯一、⊆ `{social, basic_pension, pension_product}`；枚举外 → `unsupported_holder_type`。
- `cursor` 服务端 opaque；`null` 表示第一页；损坏/跨报告期 → `invalid_cursor`。
- `limit` 1..=1000，默认 500。

### 3.3 记录（每个 `(instrument, report_date, rank, holder_name)` 一条）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `report_date` | string | `YYYY-MM-DD` |
| `instrument` | object | `InstrumentId`，仅 A 股 `Equity`（SH/SZ/BJ 920） |
| `holder_name` | string | 来源原文，不合并 |
| `holder_type` | string | `social` / `basic_pension` / `pension_product`（服务端规则，见 3.4） |
| `rank` | number | 1..10 |
| `shares` | number | 股，`>0` |
| `free_float_ratio` | number \| null | decimal；来源百分数除以 100；旧期可为 null |
| `update_date` | string | `NOTICE_DATE`（公司披露日） |
| `source_at` | string | `UPDATE_DATE` 的 `00:00:00+08:00` |
| `observed_at` | string | 抓取时间 UTC RFC3339 |
| `source_url` | string | 该记录的原始请求 URL |
| `raw_sha256` | string | 该页原始响应字节的 64 位小写 hex |
| `revision` | string | `UPDATE_DATE:shares:raw_sha256[..12]` |
| `next_cursor` | string \| null | 页级；同一页每条相同；最后一页 null |
| `complete` | bool | 页级；同一页每条相同；必须等于 `QueryResponse.complete` |
| `evidence` | object | 标准 `SourceEvidence`（provider / source_at / observed_at / batch_id） |

### 3.4 分类规则（`institutional-holder-classification-v1`）

- `social`：`HOLDER_TYPE="全国社保基金"` **或** `holder_name` 含“社保”。后者覆盖 1 行 `600335.SH 鹏华基金管理有限公司–社保基金1804组合`（rank 8，`HOLDER_TYPE="其它"`）。2026Q3 A 股口径：746 行/598 只。
- `basic_pension`：`HOLDER_TYPE="基本养老基金"`。2026Q3 A 股：190 行/175 只。
- `pension_product`：`holder_name` 含“养老金产品”；类型实测为 其它 / 其他理财产品 / 企业年金。2026Q3 A 股：138 行/127 只。
- `holder_name` 保留原文；服务端不合并同名账户；分类规则版本化并随记录证据可追溯。

### 3.5 Provider 完整性算法（拍板后实现）

1. 校验 `report_date` 与 `holder_types`；用该 `END_DATE` 的全市场 count（pageSize=1）做 sentinel；count=0 → `report_not_published`。
2. 用 100 代码一段的 `SECUCODE>=`/`<=` 区间扫全 A 股（000/001/002/003、300/301/302、600/601/603/605、688/689、920），每段 `pageSize=2500` 单页；要求 `count == len(rows) <= 2500`；空段允许 `返回数据为空`（0 行），但必须通过 sentinel 校验。
3. 查询 B 股段（200/201/900）仅用于 sentinel 扣减；B 股行不进入结果。
4. 完整性校验：`sum(A 段行数) == 全市场 count - sum(B 段 count)`；不等则重试空/短段一次，仍不等 → typed `partial_page`，不得 `complete=true`。
5. 去重 `(instrument, rank, holder_name)`；过滤 `rank<=10`；按 3.4 分类。
6. 按 `report_date` 缓存完整快照（含每段 raw sha256、URL、count、observed_at）；后续分页从缓存切，不重复打东财。
7. 任一段 `source_schema_changed` / 传输失败 / sentinel 漂移 → 整次失败；不返回半份快照。

成本：初版 160 个 A 段 + 30 个 B 段 + 20 个旧三板 NQ 段 + 1 个 sentinel ≈ 211 请求/季度，1 rps ≈ 3.5 分钟；后续 `578b5e2` 用 `HOLDER_RANK<=10` + 200 代码段降到 106 请求、实测约 107 s/季度（未部署时 live 仍为 211 请求）。20 期回填按初版约 70 分钟。

### 3.6 分页、缓存、限流

- 快照完整物化后按 `(instrument code, rank, holder_name)` 稳定排序；cursor = base64(`{report_date, holder_types_hash, snapshot_hash, after_key}`)。
- `limit` 1..=1000；`complete=true` 只在最后一页；`next_cursor=null` 且 `complete=true` 才算完整。
- 1 rps；单请求 15s；429/5xx 重试 2 次；schema 变化不重试。
- 缓存按 `report_date + snapshot_hash`；重复请求不重新打东财。

### 3.7 错误映射

| reason_code | retryable | gRPC |
| --- | --- | --- |
| `invalid_report_date` | false | InvalidArgument |
| `unsupported_holder_type` | false | InvalidArgument |
| `invalid_cursor` | false | InvalidArgument |
| `report_not_published` | true | FailedPrecondition |
| `rate_limited` | true | Unavailable（带 `retry_after_ms`） |
| `upstream_unavailable` | true | Unavailable |
| `source_schema_changed` | false | FailedPrecondition |
| `partial_page` | true | FailedPrecondition |

### 3.8 规则/准入/证据

- 新增 **BR-076**（当前最高 BR-075，`docs/business_rules.md:1283`）：固定本 op 的季度末边界、A 股口径、`rank<=10`、`holder_type` 规则、PIT 键含 rank、`NOTICE_DATE`/`UPDATE_DATE` 分工、空 vs 未披露、`complete` 语义。
- `admissions.tsv` 新增 `magic-eastmoney-rs / Eastmoney / INSTITUTIONAL_HOLDINGS_ADMITTED` 行；provider crate 加同名常量，Gate C 前 false、通过后 true。
- 不新增 host；`http-transports.tsv` 不变。
- 证据：每段原始响应字节 + sha256 + URL + fetched_at；按 `report_date` 归档。原始字节不随每条 gRPC 记录返回。

### 3.9 明确不做

- 不使用 `HolderCounts` 冒充持有人明细；不扩 `HolderCount`（会破坏现有消费者）。
- 不做全市场 `pageNumber` 翻页；不做无完整性校验的候选桶。
- 不返回 B 股；不返回 rank 11..20；不返回 `other` 持有人。
- 不合并同名持有人；不做模糊名称归一；不在服务端推断“国家队”等实体。
- 不把原始响应字节放进 gRPC；不新增第二采集路径；不直连任意 URL。
- 不提供账户、现金、持仓、委托或成交数据（BR-035 边界）。

## 4. 影响面与风险

| 变更 | 涉及文件 | 风险 |
| --- | --- | --- |
| 新 op（proto 枚举+RPC） | `market.proto`、`READ_OPERATIONS`（+长度断言）、`Operation`、`app.rs` 两处 | 中：`contract_sha256` 变化 → Mac 旧 bundle fail-closed；按当前 pin 策略重生成/重钉 |
| composition handler + schemas | `grpc_production.rs`（注册+处理器+schema 常量）、覆盖测试 | 中：180 请求/季度、缓存与 sentinel 校验需实测 |
| 准入/规则/文档 | `admissions.tsv`、`business_rules.md`（BR-076）、`grpc-external-api.md`、新合同文档、bundle 脚本 | 低-中：计数四处 + RPC 列表 + bundle rpcCount 两处 |
| 证据 | 每段 raw bytes + sha256 + URL；20 期约 340 MB 未压缩 | 中：需定压缩/保留策略 |
| 部署 | rebuild、cutover、bundle 重生成、Mac 适配 | 中：非纯文档变更，`binary_sha256` 必变 |

## 5. 2026Q3 基线（Gate C 对照）

A 股口径、`rank<=10`、去重后：

| 族 | 行数 | 股票数 | 备注 |
| --- | ---: | ---: | --- |
| 社保（名称含“社保”） | 746 | 598 | 其中类型 `全国社保基金` 745 行；1 行在 `其它`；与 Mac 的 598 只一致 |
| 基本养老（`HOLDER_TYPE="基本养老基金"`） | 190 | 175 | Mac 的 154 只仍待对齐 |
| 养老金产品（名称含“养老金产品”） | 138 | 127 | 其它 91 / 其他理财产品 38 / 企业年金 9 |

B 股（200/201/900）不计入；2026Q3 B 股段实测 200=390 行、900=420 行，201 段待 Gate C 精确查询。A 段 150 个区间 55,729 行 + 302xxx 10 行；与全市场 56,559 行的差额由 B 股段与待查前缀解释，Gate C 必须用 sentinel 对齐到 0 差。

## 6. 决策点（按编号拍板）

**D1 — 形态/命名/编号。** (a) 新增 op `InstitutionalHoldings`，建议枚举 68，记录 schema 用单数 `magic.market.institutional_holding`【推荐：与仓库先例一致、不破坏 HolderCounts】；(b) 记录 schema 保留 Mac 草案的复数名（适配层少改一处，但与仓库先例不一致）；(c) 扩 `HolderCount`（否决：破坏既有消费者且字段不足）。

**D2 — 市场口径。** (a) 仅 A 股（SH/SZ/BJ 920；B 股 200/201/900 排除）【推荐：与 Mac 598 只口径一致】；(b) 含 B 股（会改变 598/175 等基线，且 Mac 股票池不含 B 股）。

**D3 — 完整性算法。** (a) 100 代码区间分块 + sentinel 校验【推荐：已证无跨页重复、单页取全、约 3 分钟/季度】；(b) 全市场 `pageNumber` 翻页（否决：39 条跨页重复、集合差 573/546 行）；(c) 按 Mac 股票池逐票（可行但 35 分钟起，且不覆盖池外股票）。

**D4 — 分页形状。** (a) 请求 `cursor` + 记录级 `next_cursor`/`complete`（页级字段重复），`limit` 1..1000【推荐：不改共享 `QueryResponse`】；(b) 不加 cursor，单次最多 2,500 行（超过即错误）；(c) 给 `QueryResponse` 加 `next_cursor` 字段（改共享信封，波及所有 op，不推荐）。

**D5 — 回填范围。** (a) 20 期（2021Q4–2026Q3）一次性回填【推荐：来源 2017 起有数据，约 1 小时】；(b) 只做增量，历史由 Mac 研究数据保留。

**D6 — 已拍板四项确认。** (a) 按 §3.4 / §3.3 / §3.8 执行：`holder_type` 服务端规则、PIT 键 `(instrument, report_date, rank, holder_name)`、`raw_sha256 + source_url + 服务端留档`、Gate C 用冻结原始行【推荐：用户 2026-12-07 已按建议锁定】；(b) 有修改（请注明）。

## 7. 未验证项（Gate C 前不写成结论）

1. `201xxx` B 股段与其它遗留前缀（430/830/870 等）的精确行数；A 段 + B 段 + sentinel 必须对齐到 0 差。
2. Mac 的“基本养老 154 只”与本次 A 股 175 只的差异来源（口径、日期或十大股东 vs 十大流通股东）。
3. `FREE_HOLDNUM_RATIO` 是否严格流通口径；需含限售股样本对照。
4. `NOTICE_DATE` / `UPDATE_DATE` 在 20 期内的差异分布；当前只测了 2026Q3 的 20 行差异。
5. 180 个连续请求在 1 rps 下的长期稳定性；当前只测了 10 次同查询。
6. 原始证据 20 期约 340 MB 的压缩/保留策略。
7. 扫描期间来源更新导致 sentinel count 漂移时的重试/快照切换策略。
8. 空区间的“真空”与“瞬时空”区分；依赖 sentinel 总量校验，单段无法自证。

## 8. 价值评估与拆分

- 价值：解封 Mac 盘后 PIT/推送；季度粒度、可缓存、可复现；不新增 host、不新增第二采集路径；把 `holder_type`、PIT 键、rank、A 股口径、空/未披露写死在规则里。
- 不做它的代价：Mac 继续只有 `HolderCounts`，无法得到社保/养老金持仓、买卖点与推送。
- 拆分（按 Gate 顺序）：
  1. 合同批次（proto / READ_OPERATIONS / Operation / app.rs / 长度测试）；
  2. composition 批次（registry + handler + schema + 区间扫描 + sentinel + 缓存 + 覆盖测试）；
  3. 规则文档批次（BR-076、grpc-external-api.md、合同文档、bundle 计数）；
  4. 证据批次（Gate C：2026Q3 20 行逐字段 + 三族基线 + 分页/空/未披露/重述/限流 + sentinel 0 差）；
  5. 部署批次（Gate D：rebuild + bundle 重生成 + Mac 适配 + pin 策略）。

## 9. 拍板与实施记录

- 2026-12-07：用户已按建议锁定 `holder_type` 服务端规则、PIT 键含 rank、`raw_sha256 + source_url + 服务端留档`、Gate C 冻结原始行对照。
- 2026-12-07：D1a / D2a / D3a / D4a / D5a / D6a 全部按推荐拍板；进入 Gate B（合同 → composition → 规则文档 → Gate C 证据；Gate D 前不部署）。
- 2026-12-07 Gate B 已完成：proto/`READ_OPERATIONS`(68)/`Operation`/`app.rs`、core 类型与 trait、Eastmoney provider、composition handler + 快照缓存 + cursor 分页、BR-076、合同文档、admissions 行、bundle 计数（67→68）。
- 2026-12-07 Mac 复核后补：记录新增 `holder_type_rule_version=holder-type-v1`；Gate C 附件落在 `docs/evidence/2026-12-07-institutional-holdings-gate-c/`（1,074 条快照 hash、20 行对照、154→175 清单、错误探针）。
- 2026-12-07 Gate C provider 证据：5 次 live/serial 运行均为 `records=1074`、`Social=746`、`BasicPension=190`、`PensionProduct=138`、`complete=true`；1,074 条逐条对照原始分区快照 `missing=0`、`field mismatches=0`；`2026-12-31` 返回 typed `report_not_published`。
- 2026-12-07 Gate C gRPC 端到端：本地 server（Gate B + `4cbb94f` 启动修复）在 `10.211.55.3:50071` 返回 page1 500/false、page2 500/false、page3 74/true，三页 1,074 条 distinct；`report_date=2026-12-31` 的日志为 `stage=report_not_published`。
- 2026-12-07 Gate D：`d1b18a3` 已上线（NQ sentinel 热修；identity 见 README 部署记录）；bundle `2026-12-07.2`（RPC 68）已交付；blocking deadline 提到 900 s；20 期回填 20/20 完成（20,671 行）。剩余：Mac 重钉/单数 schema 适配。
- 未提交文件：本设计文档（新增，未 commit）；无 proto/provider/测试改动。

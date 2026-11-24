# Gate A 设计：Qualified Trading Facts Authority（Windows 权威事实交付）（2026-11-03）

状态：待批准（决策点见 §6，按编号拍板后进入 Gate B；本文件不写代码，不预占 op 名称/编号）

问题 op：当前 0 个；拟新增 1 个组合级只读 op（条件性，名称/编号随拍板）

现有可交付权威源：0 个

---

## 1. 问题与依据

Mac 侧的三处消费链仍在同一个 reason_code 上失败：

- 候选入池 `recorded=0`；
- AccountMode / 账户 metrics 只能保守评估；
- 行情价带无法完成 `qualified_price_band`。

实际日志（Mac `monitor-manual-20261102.log`，2026-11-03 13:55–14:00）同时出现：

```
[AccountMode-hook][BR-108] metrics unavailable; evaluate conservatively:
remote realtime quote 001216: 001216 qualified trading facts unavailable
reason_code=trading_fact_contract_not_delivered:
qualified trading facts authority contract is not delivered

[PaperLedger-account] paper risk context unavailable:
BR-134 complete account metrics are unavailable

[I-03][BR-098] 快照批次拒绝: 601999 2026-11-03 lifecycle unavailable
reason_code=trading_fact_contract_not_delivered
```

Mac 侧要求的事实不是“再拼一份 metadata”，而是一份独立的 authority 合同。Mac 已实现：

- `TRADING_FACTS_AUTHORITY_SCHEMA = "magic.market.qualified_trading_facts"`；
- `TRADING_FACTS_AUTHORITY_SCHEMA_VERSION = 1`；
- `TRADING_FACTS_AUTHORITY_CONTRACT_VERSION = "qualified-trading-facts-authority-v1"`；
- `publish_authority_batch` 整批校验、整批拒绝；
- `QualifiedTradingFactsGateway::acquire` 在未发布时继续返回 `ContractNotDelivered`。

对应 Mac 文件：`src/data_gateway/trading_facts_authority.rs:38-43`、`:360-407`；`src/data_gateway/qualified_trading_facts.rs:737-771`。读的是共享目录 `\\Mac\Home\Desktop\Quant\stock_analysis`，本轮未修改 Mac 文件。

### 1.1 Windows 2026-10-15 已经拒绝过一次

Mac 交付单是：

`client-bundle/WINDOWS_TRADING_FACTS_AUTHORITY_DELIVERY_REQUEST_20261014_V1.md`

Windows 回执是：

`client-bundle/WINDOWS_QUALIFIED_TRADING_FACTS_AUTHORITY_REPLY_20261015_V1.md`

回执结论逐项写明：本侧没有任何一项能满足“非空 `source_at` + 权威版本/生效区间”的要求，且停牌在本侧没有来源；当时没有实现 op，也没有用默认值拼样本。该结论与本次核查一致，不是新的阻塞。

### 1.2 为什么不能复用 op 67

`QualifiedTradingFacts`（op 67）是 **provider-sourced 观察值**，不是 authority：

- 合同文档写明 `quality` 恒为 `provider_observed`，`authoritative` 永不产出（`docs/integrations/grpc-qualified-trading-facts.md:3-5、:59`）；
- 显式请求 `suspension` 直接 typed `Unsupported`，reason 原文 `no admitted suspension source exists for qualified trading facts`（同文件 `:24、:80`；实现 `crates/magic-market-composition/src/grpc_production.rs:4699-4705`）；
- 注册 scope 自述“no suspension source; no historical price band”（`grpc_production.rs:669-684`）；
- BR-071 把上述边界写成规则（`docs/business_rules.md:1396-1414`）。

把 op 67 的结果改标成 authority，会同时违反 BR-071 的 provider-observed 边界、BR-050 的“派生数据产品不得任意重标”边界和 BR-009 的准入证据要求。它只能继续作为观察值，不能承载本合同。

### 1.3 缺口分类

这不是“字段名没对齐”或“再加一个 JSON 字段”的问题。按 Gate A 的分类：

| 类别 | 现状 | 结论 |
| --- | --- | --- |
| source | 没有已准入的交易所权威静态/历史源 | 首要阻塞 |
| fields | 停牌、退市/生命周期覆盖、价格带版本/生效区间不完整 | 结构性阻塞 |
| evidence | 多数候选文件只有生效日，没有可证明的 `source_at`；不能拿文件名日期代替 | 证据阻塞 |
| identity/rules | Mac 合同和 BR-071 已明确 authority 与 provider-observed 分开 | 规则不支持复用 op 67 |

---

## 2. 现状核实

### 2.1 Windows 现有 op 67

`register_qualified_trading_facts` 注册的是 `Composition`，内部只做：

1. TDX `SecurityMetadata`（lifecycle 的 `listed_on` 等）；
2. 腾讯 `MarketStatistics`（观测快照日价格带）。

实现入口：`crates/magic-market-composition/src/grpc_production.rs:661-686`；执行体：同文件 `:4584-4613`；请求边界 `:4624-4718`。没有停牌读取，也没有权威价格带版本。

请求 schema 为 `magic.market.qualified_trading_facts.request`（`:238-243`），与 Mac authority 所需的证据结构不是同一语义。

### 2.2 Mac 消费合同

Mac `trading_facts_authority.rs` 的严格解析要求：

- `instrument`：交易所、6 位代码、`asset_class=Equity`；
- `lifecycle`：`listed_on`、`delisted_on`（可为 null）、`covered_through`；
- `price_regime`：`board`、`is_st`、`tick_micros`、`lower_price_micros`、`upper_price_micros`、`effective_from`、`effective_through`、`version`；
- `suspension`：`covered_from`、`covered_through`、`windows[]`；
- `evidence`：`provider`、`source`、`source_at`、`observed_at`、`batch_id`；
- `contract_version = qualified-trading-facts-authority-v1`；
- `fresh_through`。

硬约束包括：`source_at` 非空且不晚于 `observed_at`；`covered_through` / `fresh_through` 覆盖请求日；价格带上下限为正且能被 tick 整除；停牌窗口升序、互不重叠、落在覆盖区间内；空 `windows` 只有在来源证明覆盖区间内无停牌时才成立。任何一条不满足，整批拒绝。

`publish_authority_batch` 在生产代码中没有调用方；按 Mac 侧文档，取数接线也尚未完成。因此即使 Windows 今天给出一个 JSON，没有 Mac 的 publisher 接线也不会解封。

### 2.3 可考虑的官方来源，但尚未准入

以下来自仓库研究文档 `docs/integrations/research/2026-10-08-h08-historical-status-product-requirements.md`，是候选来源，不是已准入能力：

| 候选来源 | 可能提供的字段 | 仍然缺什么 |
| --- | --- | --- |
| SSEINFO 行情历史数据（L1 历史快照） | `PhaseCode`、`InstrumentStatus`、`TradingPhaseCode` 等源字段 | 需要历史产品权限、实际文件、全交易时段覆盖规则；快照间隔/压缩使“无记录”不能直接等于无停牌；`source_at` 仍需源字段或交付回执证明 |
| SSEINFO `cpxx0201` 静态文件 | 上市日、tick、限价类型、上下限数值（仅限价类型 `N` 的控制值） | 退市日/`covered_through` 没有证明；无历史版本；LDDS 需要 SSEINFO 合同和权限；部分无涨跌停状态不能填入正数 |
| SZSE FTS `securities_YYYYMMDD.xml` | `ListDate`、`SecurityType`、`SecurityStatus`（含停牌/ST/退市整理状态） | 记录的是生效交易日，不是首次发布时间；历史归档 SKU、保留期、修订重放和本账户权利未确认 |
| SZSE `cashauctionparams` | tick、限价设置类型、百分比/绝对限价设置 | 文档说明“有参数”不等于当日实际上下限已填充；仍需实际控制值或配套原始记录 |
| SZSE Binary `xe`/`xf` | 实际上下限（含无涨跌停 sentinel） | 实时协议，不是历史归档；快照不能重传；无历史 SKU/权利证明 |

`docs/integrations/admissions.tsv` 当前只有 Sse 交易日历的准入行（第 38 行），没有交易所静态/历史权威事实 provider 行。研究文档也明确：SSEINFO 需要既有 LDDS 连接和合同；深圳历史 SKU/权利未确认；没有取得任何实际文件或授权。

### 2.4 目前能下的结论

- 现有 Windows 来源不能生成 Mac 合同要求的完整 authority 记录；
- 不能把 op 67 的 provider-observed 观察值改标为 authority；
- 不能拿“文件名日期”当 `source_at`，也不能拿空 `windows` 表示“没有停牌数据”；
- 在没有新来源和授权前，Mac 保持 fail-closed 是正确行为，不应由 Windows 填默认值解开。

---

## 3. 拟议变更（条件性，拍板后才进入 Gate B）

### 3.1 目标

让 Mac 的 `publish_authority_batch` 能收到一份**完整、可追溯、同源**的 authority 批次，从而使：

- `QualifiedTradingFactsGateway::acquire` 从 `ContractNotDelivered` 变为 `Available`；
- 候选入池、AccountMode 和行情价带不再因 authority 缺失被挡住。

这不是恢复 T0Evidence 的设计；T0Evidence 的 TDX quote 故障是另一条链路，见 `docs/integrations/2026-11-02-tdx-quote-outage-fallback-decision.md`。

### 3.2 来源准入

先做来源准入，不先写 op：

- 仅考虑书面授权、可提供实际文件/接口、能给出 `source_at` 的交易所或持牌来源；
- 每个来源按 BR-009 做 deterministic contract test + 有界 live probe；
- 没有样本、没有权利、没有 `source_at` 的来源不进入实现；
- 若只能拿到部分字段，明确返回不可交付，不用默认值补齐。

不在此设计中指定 provider crate 名称；来源确定后再决定是新增 provider 还是扩展现有 exchange crate。

### 3.3 合同形状

建议新增 1 个组合级只读 op，名称暂记 `QualifiedTradingFactsAuthority`（不预占编号），请求和记录的具体字段见同日交付规格：

`docs/integrations/2026-11-03-windows-qualified-trading-facts-authority-delivery-spec.md`

不复用 op 67，不修改 `SecurityMetadata` / `MarketStatistics` 记录合同。若最终选择文件交付而不是新 op，也必须保持同一记录语义和证据要求；文件路线不能绕过 Mac 的整批校验。

### 3.4 范围

- 首批只覆盖 Mac 的 watchlist / 候选池（当前约 20–60 只），不承诺全市场；
- 每条记录明确 `covered_from` / `covered_through` / `fresh_through`，不把“未覆盖”写成“无停牌”；
- 不承诺历史回填；能从某个 `covered_from` 起覆盖即可；
- 价格带只交付来源实际控制值，不做百分比反推；
- 停牌只交付来源证明的窗口；事件表不能构造“空窗口”。

### 3.5 失败语义

- 任一条记录字段缺失、越界、证据不一致 → 整批拒绝，不部分采纳；
- 无来源、无授权、无 `source_at`、覆盖率不足、停牌覆盖不完整 → typed `Unsupported` / `Unavailable` / `FailedPrecondition`，不返回空窗口或默认值；
- `complete=true` 只表示请求内每个标的都按合同产出，不表示历史全量或全市场；
- 传输超时/上游故障沿用既有错误映射，不静默降级。

### 3.6 Mac 侧接线

Windows 交付真实样本并通过 Gate C 后，Mac 才需要：

1. 将新 op 加入其 gRPC source 映射；
2. 定时取数并调用 `publish_authority_batch`；
3. 用真实样本验收 `acquire`、候选入池、AccountMode 和价带；
4. 重新生成 client bundle / 完成身份协调。

在样本和合同冻结前，不要求 Mac 先写 publisher，避免先接一个空合同。

### 3.7 明确不做

- 不把 op 67 的 `provider_observed` 结果重标为 `authoritative`；
- 不从 OHLC、成交量为零、K 线缺口、名称前缀、代码规则推导停牌/ST/板块/退市；
- 不用腾讯/ TDX 当前快照拼历史 authority；
- 不用空 `windows[]` 表示“没有停牌数据”；
- 不为未授权来源新增 HTTP/TLS 依赖；
- 不在本批恢复 T0Evidence，也不改变 ROUTE/ quote 的既有策略。

---

## 4. 影响面与风险

| 变更 | 影响 | 风险 |
| --- | --- | --- |
| 新来源准入 | 合同、权限、样本、BR-009 证据 | 高：没有授权/历史 SKU；可能只能拿到部分字段 |
| 新 op / proto | `contract_sha256` 变化、client bundle、Mac 映射 | 中：旧 bundle fail-closed，必须协调重生成/重钉 |
| 新 provider + 证据 | 新模块、admissions、探针、序列负载 | 中：HTTP/TLS 依赖需 transport registry；不能绕过 |
| Mac publisher 接线 | Mac 取数、整批发布、消费断言 | 中：Windows 不控制 Mac 发布；需要两侧联调 |
| 数据质量 | 停牌/退市/无涨跌停 sentinel 语义 | 高：错误语义会污染风险决策；必须 fail-closed |
| 文件路线（备选） | 无 proto 变化，但 bundle/文件更新和 Mac 读取 | 中：不能证明实时新鲜度；需版本/哈希/回滚 |

成本顺序：来源权利与样本 > 新来源 provider > 新 op + bundle > Mac 接线。没有来源权利时，前两项无法用代码替代。

---

## 5. 未验证项（Gate C 前不写成结论）

1. SSEINFO 历史产品是否对本账户开放、是否能提供上述字段的实际历史文件；
2. SZSE FTS / Binary 的实际历史 SKU、保留期、修订重放和访问权利；
3. 候选来源是否有可证明的 `source_at`（不是文件名日期、不是下载时间）；
4. 能否从 L1 快照构造“全交易时段无停牌”的证明，而不是把快照缺失当停牌或反之；
5. 交易所文件是否能证明 `delisted_on` 和 `covered_through`，而不只是上市日；
6. 价格带无涨跌停/无控制值 sentinel 在 Mac 合同中如何表达；当前合同只接受正数、可被 tick 整除的上下限；
7. 首批 20–60 只标的的实际覆盖率和缺口；
8. Mac `publish_authority_batch` 生产接线尚未完成，尚未有端到端正例；
9. 新 op 的 payload 上限和 bundle 影响未实测。

---

## 6. 决策点（按编号拍板）

**D1 — 是否推进来源准入。**
(a) 先批准“来源准入调研/试点”，不批准生产实现【推荐：当前无授权样本，先用最小成本证实字段、`source_at` 和覆盖率】；
(b) 暂不立项，继续 fail-closed；
(c) 直接进入生产实现（否决：没有证据，必然只能填默认值）。

**D2 — 交付载体。**
(a) 新增组合级 op【推荐：与现有 gRPC 消费方式一致，能统一处理沪深来源】；
(b) 版本化文件随 client bundle 交付（无 proto 变化，但 Mac 需文件读取/版本管理，新鲜度较弱）；
(c) 扩展 op 67（否决：provider-observed 合同不能承载 authority）。

**D3 — 范围。**
(a) 首批仅 watchlist / 候选池（约 20–60 只），明确覆盖日期【推荐】；
(b) 直接全 A 股（来源和历史覆盖成本未证明，否决）。

**D4 — 停牌语义。**
(a) 只接受来源给出的每日状态/完整覆盖窗口【推荐】；
(b) 用交易所事件表拼窗口（不能证明“空窗口”，否决）；
(c) 不交付停牌（Mac 仍无法解封，否决）。

**D5 — 证据时间。**
(a) 必须有来源提供的 `source_at`，且不晚于 `observed_at`【推荐】；
(b) 用文件生效日 00:00 代替 `source_at`（否决：不是源时间）；
(c) 用本地下载时间代替（否决：违反 BR-033/BR-050）。

**D6 — 生命周期与价格带来源。**
(a) 只用权威来源的字段，不做推导；缺字段就不交付【推荐】；
(b) 用 TDX/腾讯现有观察值补 authority（否决：证据等级不一致）；
(c) 用代码规则/名称前缀推导（否决：BR-032/BR-071）。

**D7 — 失败语义。**
(a) 任一记录不合法 → 整批拒绝，typed 错误【推荐】；
(b) 跳过坏记录返回部分批次（否决：Mac 不能部分采纳）；
(c) 用 null/空窗口补缺（否决：伪造“无停牌/无退市”）。

**D8 — 授权与上线。**
(a) 取得书面数据权利并完成 Gate C 真实样本后再上线；Mac 随后接 publisher【推荐】；
(b) 先上线再从公开页面抓取（否决：无授权、无稳定证据）；
(c) 只做文档，不设来源准入（不能解封）。

---

## 7. 价值评估与拆分

**价值（仅在 D1a + D4a + D5a + D6a 全部成立时）**

- 解封 Mac 的 authority 消费，候选入池、AccountMode、价带不再被同一个 reason_code 挡住；
- 把“authority 与 provider-observed 不得混用”固化为合同，避免以后用 op 67 或默认值绕过；
- 为后续其他权威事实提供一个可审计的交付路径。

**代价**

- 来源权利/合同、历史样本、字段验证是主要成本，不是写 op；
- 新 op 会改变 `contract_sha256`，需要 bundle 和 Mac 映射协调；
- 停牌/退市/无涨跌停的语义边界比普通行情更严格，测试成本高。

**拆分**

1. Gate A（本文）：决定是否做来源准入、载体和范围；
2. 来源准入批次：合同/权限、实际样本、`source_at`/覆盖率探针；
3. Gate B：provider + op + 记录投影；
4. Gate C：真实正例、负例、整批拒绝、Mac 适配器验收；
5. Gate D：bundle/identity 协调、Mac publisher 接线、部署与回滚。

若 D1b，以上 2–5 不启动；Mac 继续 fail-closed。不能用 op 67 或默认值替代。

---

## 8. 拍板与实施记录

待填。拍板时请按编号回复，例如 `D1a / D2a / D3a / D4a / D5a / D6a / D7a / D8a`；本文件不预占 op 名称和编号。

# Gate A 设计：本地终端交易状态观测族（suspension / 上市 / 涨跌停旁证）（2026-10-17）

状态：待批准（决策点见 §6，按编号拍板后进入 Gate B）

问题 op：**无**。本设计不新增 unary op、不改任何既有合同；产出为本地终端监视器的一条**新事件观测族**（`magic.market.monitor.trading_status`）。若 D5 选 (b)（并入 op 67 的 unary 路径），则需另案合同变更。

## 1. 问题与依据

- P0-1（Mac `2026-10-17-p01-provider-sourced-trading-facts-spec.md`）的 `suspension` 在 op 67 中**明确不交付**，原因是本仓"零停牌来源"。同期结论：上市日已有 TDX 元数据（op 67 `listed_on`），涨跌停已有腾讯 `MarketStatistics`（op 67 快照日价带）。
- 2026-10-17 对本地终端（`TdxW.exe` PID 510176，`127.0.0.1:17709` 监听）做了只读诊断，发现**未放行的方法**里存在停牌相关字段：

| 方法 | 实测字段（600519，2026-10-17 只读探针） | 含义（待验证） |
| --- | --- | --- |
| `get_more_info` | `TPFlag="0"`、`StopJYDate_Recent="0"`、`ZTPrice="1444.27"`、`DTPrice="1181.67"`、`HqDate="20261016"` | 停牌标志、最近停牌日、涨停价、跌停价、行情日期 |
| `get_stock_info` | `J_start="20010827"`、`IsQuitGP="0"`、`IsSTGP="0"` | 上市日、退市标志、ST 标志 |

- 同一时刻腾讯 `MarketStatistics` 的涨跌停为 `1444.27 / 1181.67`，与终端 `ZTPrice/DTPrice` 完全一致（旁证，不构成准入）。
- `TPFlag=0` 只证明了"未停牌"这一侧；`TPFlag=1` 的语义**必须用真实停牌样本验证**（§7）。

## 2. 现状核实（逐项引行号）

### 2.1 本地终端通道与白名单

- 只读、零配置、仅 loopback：`docs/integrations/tdx-local-terminal.md:3`（状态）、`:6-20`（产品边界）、`:22-33`（TQ-Local HTTP，`POST http://127.0.0.1:17709/`）。
- 方法白名单是**封闭枚举**：`crates/magic-tdx-local-rs/src/loopback.rs:21-37`（`TqReadMethod::{EquityUniverse, PriceVolume, MarketSnapshot}` → `get_stock_list` / `get_pricevol` / `get_market_snapshot`）。新增方法必须改这个枚举与请求/解析代码。
- 规则：`docs/business_rules.md:574`（BR-043）——逐族默认 false、独立准入、禁止冒充 `ProviderId::Tdx`、禁止账户/资金/委托类方法（BR-035 边界）。

### 2.2 既有准入状态

`docs/integrations/admissions.tsv:39-44`：

- 已准入：`LOCAL_TERMINAL_PRICE_ADMITTED`、`LOCAL_TERMINAL_CUMULATIVE_AMOUNT_ADMITTED`、`LOCAL_TERMINAL_CUMULATIVE_VOLUME_ADMITTED`、`LOCAL_TERMINAL_PREVIOUS_CLOSE_ADMITTED`、`LOCAL_TERMINAL_OHLC_ADMITTED`；
- 阻塞：`LOCAL_TERMINAL_SOURCE_RECORD_COUNT_ADMITTED=false`（语义未证）。

停牌/交易状态此前没有任何常量或台账行；2026-10-17 实施已加入 `LOCAL_TERMINAL_SUSPENSION_ADMITTED=false` 与一条 blocked 台账行（证据未完成）。

### 2.3 事件链路（本设计的落点）

- 监视器事件 schema 由 agent 动态拼装：`crates/magic-market-tdx-agent/src/client.rs:456`（`magic.market.monitor.{event_kind}`）；准入状态逐 event kind 计算：同文件 `:464-497`（当前识别 `observation` / `snapshot_observation` / `analysis`，未知 kind 一律 false——新增 kind 在 agent 未改前只会保持非准入，不会误报）。
- 事件 kind 与规则名映射：`:574-577`（`price→local_price_change`、`volume→local_volume_spike`、amount→`local_amount_spike`）。
- Agent 协议**没有请求/响应通道**：`market.proto:285-291`（`AgentMessage{hello,event,heartbeat}`）、`:307-313`（`AgentCommand{ack,stop,configure_watchlist}`）。因此 unary 服务无法按需向 agent 要状态（这是 D1(b) 的成本所在）。
- 当前监视器运行参数（`~/.magic-market-data/runtime/bin/magic-market-monitor-server.args.json`）：watchlist 2 只、`--poll-interval-ms 2000`、`--snapshot-cadence-poll-cycles 5`、`--max-response-bytes 131072`、`--max-event-bytes 65536`。

### 2.4 历史 K 线与其它类目的边界

- 终端另有 `get_market_data`（K 线：1m/5m/15m/30m/60m/1d/1w/1mon，含复权与填充参数，官方文档索引页列明）。本设计**不纳入**（已有 TDX 公共协议/腾讯/东财历史线；且此前一次日线探测超时）。
- 资金流/公告/研报不在终端通道内（已有东财/巨潮/东财研报通道）。

## 3. 拟议变更（按推荐形态：新事件观测族）

### 3.1 终端侧（magic-tdx-local-rs）

- `TqReadMethod` 增加 `MoreInfo`（`get_more_info`）；可选 `StockInfo`（`get_stock_info`，仅当 D2(b)）。
- 新请求构造：`{"id","method":"get_more_info","params":{"stock_code":"600519.SH"}}`（实测可用，返回 `result` 对象；`ErrorId` 必须为 `"0"`，否则 typed 失败）。
- 解析与类型：
  - `TPFlag`：字符串 `"0"`/`"1"` → `suspended: bool`；非 `0/1` → fail-closed（不猜）。
  - `StopJYDate_Recent`：`"YYYYMMDD"` 或 `"0"` → `last_suspension_date: Option<IsoDate>`（`0` → null，**语义待 §7 验证**）。
  - `HqDate`：`"YYYYMMDD"` → 状态对应的**行情日期**（`status_date`），不是本地日期。
  - 响应无逐条源时间戳；`observed_at` 仍是本地观测时刻（BR-043 语义）。
- 资源边界沿用现有：单请求串行、`--connect/read/write` 超时、`--max-response-bytes`；`get_more_info` 实测响应约 1–2 KB/只。

### 3.2 监视器（magic-market-monitor）

- 新增 `trading-status` 采样：复用快照档（默认每 `--snapshot-cadence-poll-cycles` 轮询一次）或独立 `--trading-status-cadence-poll-cycles`（D4）。
- 事件负载（JSON，schema `magic.market.monitor.trading_status` v1）：
  ```json
  {"type":"trading_status","instrument":"600519.SH","status_date":"2026-10-16",
   "suspended":false,"last_suspension_date":null,
   "observed_at_utc":"...","status_admitted":false}
  ```
- `status_admitted` 恒随准入常量（默认 false）；agent 端 `event_admission` 只在该 event kind 上读取它（与现有 `price_admitted`/`volume_admitted` 同构）。在 agent 分支落地前，未知 kind 按既有 default 处理为 false。
- 缺少 `TPFlag`/`HqDate`、非 `0/1`、`ErrorId≠0`、终端退出 → 不发事件（fail-closed），不推断"未停牌"。

### 3.3 Agent（magic-market-tdx-agent）

- `event_admission` 增加 `"trading_status"` 分支（读 `status_admitted`）；kind→规则名映射若无对应规则则不映射（本族不发异动事件，只是观测）。
- 无 proto 变更。

### 3.4 规则与台账

- 新增 **BR-072**（最后一条 BR-071，`docs/business_rules.md:1387`）：本地终端交易状态观测边界——仅当前观测（`status_date` = 源 `HqDate`）、无历史、无存储、`suspended=null ≠ false`、`TPFlag` 非 `0/1` 即失败、`ProviderId::LocalTerminal`、逐族独立准入。
- `admissions.tsv` 新增行：`LOCAL_TERMINAL_SUSPENSION_ADMITTED=false`（先 blocked，Gate C 证据后再翻 true）；若 D2(b) 另加 `LOCAL_TERMINAL_LISTING_STATUS_ADMITTED`、`LOCAL_TERMINAL_PRICE_BAND_CROSSCHECK_ADMITTED`。
- 文档：`tdx-local-terminal.md` 增补方法/字段/边界与实测；兼容表 `tdx-local-terminal-compatibility.tsv` 的 `method_set` 增加 `get_more_info`、`last_live_date` 更新。

### 3.5 明确不做

- 不做历史停牌（无来源；不落盘、不建索引）；
- 不从公告/涨跌停/成交量推断停牌；
- 不改 op 67（本批）；
- 不新增 unary op、不改 `market.proto`（D1(b) 除外）；
- 不扩 `get_market_data`（K 线）、不碰账户/资金/委托类方法。

## 4. 影响面与风险

| 面 | 文件/对象 | 风险 |
| --- | --- | --- |
| 终端客户端 | `magic-tdx-local-rs`（方法枚举/请求/解析/测试） | 中：字段语义（TPFlag/StopJYDate）未证前不能标记 admitted |
| 监视器 | `magic-market-monitor`（新采样 + 负载 + 配置解析） | 中：新增轮询频率；停牌股可能无行 → 必须 fail-closed |
| Agent | `magic-market-tdx-agent`（event_admission/kind） | 低：无 proto 变更 |
| 规则/台账/文档 | `business_rules.md`、`admissions.tsv`、`tdx-local-terminal*.md` | 低 |
| 下游 | Mac 事件消费端需识别新 kind（加性） | 低：未知 schema 忽略即可，不触发重钉 |
| 合同 | **无 proto 变更 → `contract_sha256` 不变 → 无需重生成 bundle** | 低（与本批价值相比是主要优点） |

## 5. 被否决方案（含规则依据）

- **服务端直连 17709**：违反 BR-043 的产品边界（provider 不得依赖交互会话/终端进程；服务可能以无终端会话运行）。否决。
- **服务端落盘历史停牌**：违反本仓"不存储/不建索引"的既有边界；需要新的保留/审计规则，超出本设计。否决（可另案）。
- **用公告推断停牌**：属于推断，违反 fail-closed 与"空数组≠无停牌"的既有结论。否决。
- **`TPFlag` 缺失按"未停牌"处理**：禁止。缺失即 unknown/不发事件。否决。
- **把 `ZTPrice/DTPrice/J_start` 再准入一份**：op 67 已有更完整来源（腾讯 `MarketStatistics`、TDX 元数据）；重复准入没有收益（D2(b) 保留为交叉校验选项）。

## 6. 决策点

**D1 — 出口形态。**
(a) 监视器新事件观测族（不改 proto、不改 op 67）【推荐：唯一不触发重钉、且与既有事件链路同构】；
(b) Agent 增加请求/响应，把状态并入 unary（需 proto 双向扩展 + op 67 修订 + Mac 重钉）；
(c) 服务端直连终端（否决，见 §5）；
(d) 落盘历史（否决，见 §5）；
(e) 不交付（维持 unknown）。

**D2 — 字段集。**
(a) 仅停牌双字段 + `status_date`（`TPFlag`、`StopJYDate_Recent`、`HqDate`）【推荐：唯一缺口，成本最低】；
(b) 全量（再加 `ZTPrice/DTPrice/J_start/IsQuitGP` 作旁证/交叉校验）。

**D3 — 事件族命名。**
(a) kind=`trading_status`，schema=`magic.market.monitor.trading_status` v1【推荐，与 `price/volume/amount` 命名风格一致】；
(b) kind=`suspension_status`（更窄但把未来字段锁死）。

**D4 — 采样频率。**
(a) 复用快照档（每 5 个轮询 ≈10s）【推荐：停牌状态变化低频，成本可控】；
(b) 独立慢周期（如 60s）；
(c) 每日一次（盘中停牌可能漏）。

**D5 — 与 op 67 的关系。**
(a) 本批不动 op 67；事件先给监控/消费侧用；若 Mac 需要在 op 67 里看到"观测日停牌"，另案走 D1(b)【推荐】；
(b) 本批直接并入 op 67（需 agent 请求/响应 + 合同变更 + 重钉）。

**D6 — 规则。**
(a) 新增 BR-072【推荐】；(b) 仅文档不立规则。

**D7 — 准入台账。**
(a) 新常量 + `admissions.tsv` 行，初始 `false/blocked`，Gate C 证据后翻 true【推荐】；
(b) 直接先标 admitted（否决：无样本证据）。

**D8 — 兼容与证据门。**
(a) 以 `TdxW.exe 1.0.0.1`（SHA-256 `58bd2117…`）+ 兼容表更新 + 有界探针 + **真实停牌样本**为门【推荐】；
(b) 允许任意终端版本（否决：BR-043 要求 schema 兼容证据）。

## 7. 未验证项（不写成结论）

1. `TPFlag=1` 的真实语义与取值域（需至少 2 只当前停牌票，沪深各一）。
2. `StopJYDate_Recent` 的语义：当前停牌时为起始日？从未停牌为 `0`？（600519=`0` 只说明"无记录"这一侧）。
3. 停牌股在 `get_more_info` 中是否仍返回行；若不返回，事件缺失 → unknown（不是 false）。
4. `HqDate` 与状态日期的关系（周末/节假日/停牌期间是否停留在最后交易日）。
5. 深市/北交所字段一致性（目前只测了沪市 600519）。
6. `get_more_info` 的延迟与字节上界（当前仅一次 curl，未计时）。
7. 新增轮询对 TQ 服务与监视器预算的影响（参考：既有 6000 周期诊断 precedent）。
8. `get_stock_info.IsQuitGP` 是否可用于退市状态（本设计不依赖；D2(b) 才涉及）。

## 8. 价值评估与拆分

- 价值：把 `suspension` 从"零来源"变为"当前观测日有源"；不触发合同变更与 Mac 重钉；复用已准入的事件链路与监视器预算；为将来 op 67 的"观测日停牌"铺路。
- 代价：一次终端方法扩展 + 一条事件族 + 一次准入证据（含停牌样本）。
- 拆分：①终端客户端 + 单测；②监视器采样 + 事件负载 + 配置；③Agent 准入分支；④规则/台账/文档；⑤Gate C 证据（停牌样本、串行读、事件抓取）；⑥可选的 op 67 后续案（D5）。

## 9. 拍板与实施记录

**拍板结果（2026-10-17，全案）：D1a / D2a / D3a / D4a / D5a / D6a / D7a / D8a。**
- 本批不新增 unary op、不改 `market.proto`；事件族命名与字段集按 D2a/D3a；停牌样本验证前 `LOCAL_TERMINAL_SUSPENSION_ADMITTED` 保持 false。
- 实施顺序：终端客户端 → 监视器 → Agent → 规则/台账/文档 → Gate C 证据（需真实停牌样本）。

**实施记录（2026-10-17，未提交）**
- 终端客户端：`TqReadMethod::MoreInfo`（`get_more_info`）、`TqTradingStatus`（`TPFlag`/`StopJYDate_Recent`/`HqDate` → `suspended`/`last_suspension_date`/`status_date`），非 `0/1`、缺字段、`ErrorId≠0`、日期非法均 typed 失败；48/48 测试绿（含 3 个新解析测试）。
- 监视器：快照任务同批拉取状态，`ServiceEvent::TradingStatus`（`status_admitted` 取常量，当前 false）；状态失败发 `LoopbackFailure{operation=TradingStatus}`，不清金额窗口；37/37 测试绿（含新事件测试）。
- Agent：`event_admission` 新增 `trading_status` 分支（读 `status_admitted`），未知 kind 仍 false；12/12 测试绿。
- 规则/台账/文档：BR-072；`admissions.tsv` 新增 `LOCAL_TERMINAL_SUSPENSION_ADMITTED=false/blocked`；`tdx-local-terminal.md` 新增观测族说明。
- Gate C（2026-10-17 完成）：全市场 5,581 只 `get_more_info` 串行扫描（163s、0 错误）得 14 只 `TPFlag=1`；公告交叉验证 `000016.SZ` 确为停牌（终止上市事项）。证据：`docs/integrations/2026-10-17-local-terminal-suspension-probe.md`（另含 3 次串行重复读取，42 请求稳定一致）。
- 准入翻真：`LOCAL_TERMINAL_SUSPENSION_ADMITTED=true`（admissions 行 admitted，14 live / 1 serial），兼容表 method_set 增加 `get_more_info`、last_live_date=2026-10-17。
- 仍不做：历史停牌重建；`StopJYDate_Recent=0` 且 `TPFlag=1` 的 4 只样本按 `last_suspension_date=null` 交付。

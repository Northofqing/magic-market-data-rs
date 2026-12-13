# Magic Market gRPC 对接文档

## 1. 当前状态

| 项目 | 状态 |
| --- | --- |
| Protobuf v1 合同 | 已建立，可生成客户端 |
| 68 个只读数据族 RPC | 已进入 v1 Proto；新增 `TradingCalendar` SSE 签入修订交易日历、`QualifiedTradingFacts` provider-sourced 观察值与 `InstitutionalHoldings` 季度机构持仓合同 |
| 能力与健康接口 | 已进入 v1 Proto |
| TDX 动态监控列表、异动订阅、重放、Agent 流 | 已进入 v1 Proto |
| gRPC Server | 已实现并在当前 Windows 工作站运行受限联调实例 |
| Unary Provider composition | 68 个操作精确登记；66 个操作至少有一个正式 handler；`EconomicCalendar` 与 `Auctions` 仅保留显式诊断路径（前者因金十免费日历/API 已退役，后者因妙想自然语言应答表数在单次会话内不稳定而于 2026-09-21 撤回准入）；Provider 备选与诊断状态由 `GetCapabilities` 精确返回 |
| TDX 数据/异动正式准入 | 价格、累计成交量、累计成交额、昨收、OHLC 与三类带 Core 证据的 trigger/rearm 事件为生产数据；状态消息仍为 `UNADMITTED` |

另一个项目现在可以根据 Proto 生成客户端并连接当前受限联调实例。实例地址、证书和
Token 仍属于部署材料而不是稳定公共地址；迁移主机、IP 或证书后必须重新交付连接包。
2026-10-01 该工作站联调实例已更新，`OfficialPublications` 与 `OfficialPublication`
已通过实际 mTLS + Bearer 连接完成八源列表和原文抽检。部署的源码快照为
`67c832e43f36f188e4d769f409691c0b1d9a2ea2`；GetHealth 返回的程序与协议 SHA-256 已核对。
其他实例仍应以自身 GetHealth / GetCapabilities 为准。定时采集程序尚未常驻。

## 2. 合同源文件

唯一合同源：

```text
crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto
```

Protobuf package：`magic.market.v1`，当前协议版本：`1`。

调用方不得复制并自行修改 Proto。升级时以仓库内文件和 descriptor set 为准。

## 3. 网络地址

本机诊断：

```text
http://127.0.0.1:<operator-port>
```

远程部署：

```text
https://<server-name>:<operator-port>
```

- 服务不约定固定端口，端口由部署方显式提供。
- 默认只允许 loopback。
- 非 loopback 必须启用双向 TLS（mTLS）和 Bearer 认证。
- 客户端不得直接访问 TDX 的 `127.0.0.1:17709`。

当前工作站联调实例为 `https://10.211.55.3:50051`，TLS server name 是
`magic-market.local`；仅允许配置的局域网网段并强制 mTLS + Bearer。客户端材料在
服务端本机 `target/runtime/client-bundle/`，不得提交到 Git 或通过公开渠道传输。

## 4. 认证

业务客户端通过 gRPC metadata 发送：

```text
authorization: Bearer <token>
```

远程环境强制使用 mTLS；Bearer Token 是额外的应用身份，不得放进 Protobuf 请求体、
URL、日志或错误信息。服务端发布时会同时交付服务 DNS、TLS CA/证书链、客户端身份
以及服务端配置的消息、并发和流上限。

## 5. 通用请求合同

所有查询 RPC 使用 `QueryRequest`：

```proto
message QueryRequest {
  RequestContext context = 1;
  string preferred_provider = 2;
  CanonicalPayload payload = 3;
  bool allow_unadmitted = 4;
}
```

### RequestContext

```text
protocol_version = 1
request_id       = 调用方生成的非空唯一请求 ID
```

同一业务重试应保留原 `request_id`，并由调用方另外记录 retry attempt。

### preferred_provider

- 空字符串：由服务端正式 Composition/Router 选择来源。
- 非空：必须精确匹配服务端已登记 Provider。
- 不能填写 URL、IP、代理、任意 Provider 名称或动态插件名。

建议普通调用保持为空。

### allow_unadmitted

- 默认 `false`：未准入能力继续在 Provider I/O 前返回 `UNIMPLEMENTED`；
- `true`：只允许执行服务端预先登记的诊断 handler，不能注入 URL/方法/Provider；
- 诊断响应必定是 `admission=UNADMITTED`、`complete=false`，并返回
  `diagnostic_blocker`；
- 该开关只用于开发联调和证据采集，不能用于生产告警或交易决策。

服务端把 `--provider-timeout-ms` 与 `--blocking-deadline-ms` 分开配置。前者约束每次
Provider 网络调用，后者约束包含分页、解析和规范化在内的完整阻塞任务；前者不得大于
后者。这样全市场诊断可以拥有更长的有界总预算，而不会放宽任何 Provider 的单请求
HTTP 超时。

### CanonicalPayload

```text
schema         = 方法登记的请求 schema 名称
schema_version = 正整数；大多数合同为 1，新闻合同按下文使用 2
content_type   = application/json; charset=utf-8
data           = UTF-8 JSON 字节
```

第一版 gRPC 使用 Protobuf 作为传输和服务合同，现有 Rust Serde JSON 作为每个数据族的
规范化业务 payload。每个方法的 schema 名称和 JSON 字段在服务端 Provider 接入时
单独冻结；调用方遇到未知 schema/version 必须停止解析，不能忽略或猜字段。

### 新闻合同 v2

`GlobalNews` 的请求 schema 是 `magic.market.global_news.request`、版本必须为 `2`，业务
JSON 为 `{"limit":N}`。返回的每个 `magic.market.news_item` 记录同样是版本 `2`，并且
必须携带该条记录自己的完整 `evidence`。`QueryResponse.source_at` 只表示批次中最新记录
的来源时间，绝不能用它创建、补齐或覆盖逐条 evidence。
未指定 `preferred_provider` 时，生产注册表显式优先选择已准入的 `WallstreetCn`，
不依赖 Provider 注册顺序；指定来源的请求仍固定使用该来源，不会悄悄换源。

以下是两条发布时间不同的完整响应业务示例；Provider 原始 `source_at` 字符串保持不变，
而 `published_at` 可以规范化为 RFC3339，但两者必须表示同一时间点：

```json
{
  "source_at": "2026-08-19 16:15:37",
  "records": [
    {
      "schema": "magic.market.news_item",
      "schema_version": 2,
      "data": {
        "item_id": "REDACTED_NEWS_001",
        "title": "redacted title 1",
        "summary": null,
        "content": null,
        "publisher": "Jin10",
        "url": "https://example.com/redacted/1",
        "published_at": "2026-08-19T16:15:37+08:00",
        "instruments": [],
        "topics": [],
        "language": "zh-CN",
        "evidence": {
          "provider": "Jin10",
          "source_at": "2026-08-19 16:15:37",
          "observed_at": "1787127606.533354000",
          "batch_id": "REDACTED_GLOBAL_NEWS_BATCH"
        }
      }
    },
    {
      "schema": "magic.market.news_item",
      "schema_version": 2,
      "data": {
        "item_id": "REDACTED_NEWS_002",
        "title": "redacted title 2",
        "summary": null,
        "content": null,
        "publisher": "Jin10",
        "url": "https://example.com/redacted/2",
        "published_at": "2026-08-19T16:14:00+08:00",
        "instruments": [],
        "topics": [],
        "language": "zh-CN",
        "evidence": {
          "provider": "Jin10",
          "source_at": "2026-08-19 16:14:00",
          "observed_at": "1787127606.533354000",
          "batch_id": "REDACTED_GLOBAL_NEWS_BATCH"
        }
      }
    }
  ]
}
```

服务端在序列化任何记录前原子校验完整批次：逐条 Provider 和 batch ID 必须与请求/响应
一致；`source_at` 必须可按该 Provider 的真实格式解析、不得晚于该记录 `observed_at`，且
必须与 `published_at` 表示同一时间点；记录必须从新到旧，批次 `source_at` 必须等于首条
记录的原始来源字符串。缺失、混批、冲突、用批次最新时间冒充较早记录时间时，整批返回
`FAILED_PRECONDITION`、`reason_code=invalid_evidence`、`retryable=false`，不返回部分记录。

已验证并保留的 GlobalNews 原始时间格式包括：Eastmoney `YYYY-MM-DD HH:MM`；Jin10、
XinhuaFinance `YYYY-MM-DD HH:MM:SS`；Yicai 的 Provider 本地时间；CLS epoch 秒；
ThePaper `unix-ms:<毫秒>`；`observed_at` 保留秒/纳秒格式。

`InstrumentNews` 请求 schema 是 `magic.market.instrument_news.request`、版本必须为 `2`：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600000","asset_class":"Equity"},
  "start": "2026-08-19",
  "end": "2026-08-19",
  "limit": 20,
  "captured_through": "2026-08-19T16:15:37+08:00"
}
```

`captured_through` 是调用方捕获的精确 RFC3339 截止时刻，不是天数。start/end 必须同时
提供或同时省略；提供时 end 必须等于截止时刻在 Asia/Shanghai 的日期。服务端会剔除
任何发布时间晚于该时刻的记录，并从保留后的最新记录重建批次 `source_at`。服务端在
过滤前验证完整上游批次，不能用 cutoff 隐藏错误 evidence。若合法截止后无记录，返回
`ADMITTED`、`complete=true`、`records=[]`，保留真实上游 `batch_id` 与 `observed_at`，并将
批次 `source_at` 留空；该 verified-empty 不是 `invalid_evidence`。

## 6. 通用响应合同

`QueryResponse` 包含：

```text
request_id
operation
admission
selected_provider
batch_id
complete
observed_at
source_at
records[]
diagnostic_blocker
```

调用规则：

- `admission=ADMITTED` 才能作为生产数据使用。
- `complete=false` 不能被当作成功完整批次。
- `source_at` 为空表示来源没有提供可信源时间；不能用 `observed_at` 代替。
- `records[]` 中每项都有独立 schema/version/content-type。
- `diagnostic_blocker` 非空表示本次是显式诊断读取；即使 records 非空，也不能视为准入。
- `batch_id`、Provider、单位和来源证据必须原样保存。

## 7. 服务与方法

### SystemService

```text
GetCapabilities
GetHealth
```

启动后应先调用 `GetCapabilities`。RPC 存在不等于对应能力已经准入；每个能力同时返回
repository admission、runtime availability、diagnostic availability、精确范围和 blocker。

`GetHealth.observability` 是 append-only 的运行时观测快照，包含进程启动 Unix 毫秒、
单调 uptime、query started/succeeded/failed/cancelled/in-flight/rejected/timed-out、累计与最大
耗时微秒，以及 unary/blocking 并发上限和当前可用 permit。计数是进程生命周期聚合值，
没有 Provider、证券、request_id 或 payload 标签；平均耗时由调用方使用
`query_duration_micros_total / (query_succeeded + query_failed)` 计算。旧客户端忽略新增字段，
不得把这些运行时值当作 Provider 时间、数据 evidence 或准入依据。

`GetHealth.build_identity` 用于核对实际运行产物：`service_version`、构建时可用的
`source_revision`、protobuf descriptor 的 `contract_sha256`、当前进程二进制的
`binary_sha256`，以及仅在无法读取二进制身份时出现的 `identity_error`。monitor、探针和
客户端 bundle 必须比较这些字段，不能仅凭进程名或本地源码目录推断服务版本。二进制摘要
在服务进程内首次计算并缓存，不进入行情查询热路径。

本服务不持久化查询审计。客户端若同时保存请求审计与服务响应审计，必须以稳定
`request_id`/batch identity 去重，不能把同一 `HistoricalBars` 批次作为两次独立采集写入。
数据库增长、保留周期和重复落库属于客户端数据基础设施；服务端负责返回一次完整响应及其
证据。持仓 FIFO、T+1 可卖账本和 `invalid_position_ledger` 也属于账户/策略系统，不由本
市场数据服务推导或修补。

### MarketDataService

```text
HistoricalBars             MinuteData
RealtimeQuotes             MoneyFlows
OrderBooks                 Auctions
Trades                     SecurityMetadata
GlobalIndices              ForeignExchange
EconomicCalendar           FuturesDelivery
ReferenceRates             OfficialFxFixings
EconomicSeries             CompanyFilings
GlobalNews                 Announcements
MarketAnnouncements        InvestorQuestions
PolicyDocuments            SecurityProfiles
FinancialStatements        MarketStatistics
TechnicalBars              CorporateActions
BoardDirectory             BoardConstituents
BoardMemberships           ResearchReports
ResearchDocuments          Consensus
TargetPrices               SemanticSearch
FundFlowSeries             BoardFlows
MarginData                 BlockTrades
HolderCounts               LockupEvents
DividendPlans              PostCloseFlows
NorthboundDaily            LimitPools
StrongStockReasons         DragonTiger
MarketDragonTiger          DragonTigerDiscovery
MarketRankings             MarketBreadth
Popularity                 ConceptHits
OptionData                 ProviderTopNRankings
InstrumentNews            IndexQuotes
IntradayShape             T0Evidence
OutcomeDailyBars          UpperLimitPoolReview
CurrentAuctionObservations EconomicReleaseObservations
EconomicReleaseSchedule
TradingCalendar            QualifiedTradingFacts
InstitutionalHoldings
```

除可选的终端自选股镜像（§8「终端自选股镜像」）外，所有方法都是只读 unary RPC。没有账户、资产、持仓、委托、撤单或成交写接口。

Sina 集合竞价尚未成交时，现价 `0.000` 是“无最新成交价”，不是盘口协议错误。客户端应
调用现有 `OrderBooks` 并保留其五档挂单与证据；服务端不会用昨收或最佳价构造
`RealtimeQuotes.price`。这不新增 RPC，也不把 Sina 五档升级为完整 `Auctions` 合同。

## 8. TDX 价格异动订阅

### 动态指定监控标的

`Subscribe.filter.instruments` 只过滤已经采集的消息，不改变 TDX 实际监控范围。控制方先
调用 `MarketEventService.SetWatchlist`，每次传入完整的新列表：

```proto
message SetWatchlistRequest {
  RequestContext context = 1;
  repeated string instruments = 2;
}
```

只接受非空、无重复的 `EQUITY:SH:600396`、`EQUITY:SZ:000001` 或
`EQUITY:BJ:430001` 形式。列表长度不能超过当前 Agent 在
`GetListenerStatus.maximum_watchlist_instruments` 中公布的上限。例如 JSON 请求：

```json
{
  "context": { "protocolVersion": 1, "requestId": "watchlist-20260815-1" },
  "instruments": ["EQUITY:SH:600396", "EQUITY:SZ:000001"]
}
```

成功响应的 `state` 为 `restarting` 或 `unchanged`。`restarting` 只表示命令已进入当前
Agent 的有界命令队列；调用方应轮询 `GetListenerStatus`，直到
`desired_watchlist_revision == applied_watchlist_revision` 且两份列表完全相等。列表改变会
重启固定 sibling monitor、创建新 generation 并清空旧窗口/重放，不能把旧 cursor 用于
新列表。没有活动 Agent 时返回 `UNAVAILABLE`，超上限或格式错误返回
`INVALID_ARGUMENT`。

动态控制是全局全量替换，不是追加，也不会按订阅者自动合并。多个控制方需要在调用方
侧协调；普通消费者只使用 `Subscribe.filter`。

动态列表只保存在当前 Server/Agent 运行期内。Server 与 Agent 同时重启后，会重新使用
部署参数文件中的初始 `--watchlist`；如果外部系统需要持久列表，应由它保存期望值，并在
连接恢复后再次调用 `SetWatchlist`，等待 desired/applied 状态一致。

### 终端自选股镜像（可选，默认关闭）

服务器启动时设置 `MAGIC_TDX_WATCHLIST_HOME=<TDX 安装目录>` 后，`SetWatchlist` 在通过校验、
下发 Agent 命令之前，会把同一份列表镜像写入
`<install>/T0002/blocknew/zxg.blk`：

- `EQUITY:SH` → `1<code>`，`EQUITY:SZ` → `0<code>`，ASCII + CRLF。
- `EQUITY:BJ` 的块文件市场前缀未证实：含 BJ 的调用整体返回 `FAILED_PRECONDITION`，
  revision 不前进、Agent 收不到命令，不静默丢条目。
- 写入前备份到 `blocknew/watchlist-backups/zxg-<时间戳>.blk`，随后临时文件 + `fsync` +
  原子替换；不写 `zxgmore.dat`、`blocknew.cfg` 或 `gs_bak/`。
- 该文件是完整替换：原有 `1999999`（上证指数）等不能由监控列表表达的条目会被移除。
  需要保留这类条目时不要启用镜像。
- 写入成功只代表文件已替换，不代表 TDX 已刷新：必须完全退出并重启客户端
  （实测 Ctrl+R 无效）。客户端重启后会自行重建 `zxgmore.dat`。
- 未设置该环境变量时行为不变，`SetWatchlist` 不触碰任何文件。

2026-08-15 Windows 真实联调从初始单标的替换为
`EQUITY:SH:600396,EQUITY:SZ:000001`：响应为 `restarting`、desired/applied revision
均为 `1`，Agent 建立了新 generation，随后 Replay 分别收到两只标的各四条 observation。
这证明了实际采集范围发生了变化，不只是订阅端过滤。该次证据采集发生在生产准入前；
2026-08-15 后的新 generation 会把合格的 `observation` 和
`snapshot_observation` 标为 `ADMITTED`。

### 订阅事件

业务消费方调用 `MarketEventService.Subscribe`：

```proto
message SubscribeRequest {
  RequestContext context = 1;
  EventFilter filter = 2;
  EventCursor after = 3;
}
```

`EventFilter`：

- `instruments` 为空表示服务端授权范围内的全部标的；
- 非空时使用服务端发布的规范 instrument ID；
- `event_kinds` 可选择价格、成交量、成交额、状态和 reset 类事件；
- 未知值不能被当作通配符。

返回 `stream MarketEventEnvelope`：

```text
event_id
cursor.generation
cursor.sequence
event_kind
provider
instrument
observed_at
source_at
admission
payload
```

正式 TDX 原始事件包括当前价、累计成交量、累计成交额、昨收与 OHLC。`source_at`
为空表示厂商响应没有源时间，不能用 `observed_at` 代填。
`GetListenerStatus.admitted_event_families` 还列出三类 LocalAnalysis 异动；只有带合法
Core `AnomalyEvent` 的 trigger/rearm 才准入，预热、冷却与 reset 继续返回 `UNADMITTED`。

同一状态响应还提供 `replay_oldest`、当前 replay event/byte 数、活动订阅者数，以及进程
生命周期内 Agent connection/disconnection、已发布事件和 replay eviction 计数。这些字段在
既有 EventHub 状态锁中维护，不增加新锁、队列或 exporter；调用方可以用
`replay_oldest..latest` 判断当前可重放窗口，但仍必须按实际 Replay 结果处理 gap。

`analysis` 事件的 `observed_at` 来自监控器生成异动消息时绑定的触发观测时间，原始
payload 同时声明 `time_basis=local_observation_time`。Agent 接收时间和 gRPC 发送时间
都不会覆盖该值；`source_at` 继续为空。异动 frame 在顶层携带规范证券标识，订阅和
重放的 instrument filter 不依赖嵌套 payload 推断。

消费方必须持久化最后成功处理的 `generation + sequence`。generation 改变表示 TDX
重启、终端替换或服务明确重建连续性，不能把新旧 generation 拼成连续行情。

`server-internal` 是服务端本地通知的保留 generation，仅实时推送。消费方单独记录
这类通知，不能用它更新 Agent 的重放游标。Agent 使用该标识握手会收到
`INVALID_ARGUMENT`。沿用原 generation 重连时，已生效的自选股版本和有序列表必须
与上次一致，否则服务端返回 `FAILED_PRECONDITION` 并保留原重放窗口。应用新列表时
需切换 generation。如果重连时仍有待应用配置，Agent 先收到确认游标，再收到配置。

### 断线恢复

调用 `MarketEventService.Replay` 并传入最后已处理 cursor。重放是有界、同 generation、
best-effort：

- 返回成功：按 sequence 顺序处理；
- `OUT_OF_RANGE`：cursor 已早于重放窗口，调用方记录明确 gap；
- `FAILED_PRECONDITION`：尚无可用 generation、generation 不匹配或游标超前；
- 不得把重放描述为 exactly-once 或 at-least-once。

### TDX 当前准入状态

TDX `price/cumulative_volume/cumulative_amount/previous_close/ohlc` 已为 `ADMITTED`，
精确单位分别是 CNY/share、lot、CNY 和 CNY/share。它们没有源时间，`source_at`
保持空；不能据此声称 tick freshness。`source_record_count` 仍不可用。消费端必须继续
按每条 envelope、事件类型和字段 admission marker 隔离。

服务端再次解析 admitted payload，只接受带匹配 instrument、schema、字段 admission marker
和实际值的 `observation`/`snapshot_observation`。Agent 试图提升 `analysis` 或不支持的
event kind 时会被拒绝，传输层不能自行扩大 repository admission。

2026-08-17 当前部署的双标的 production replay 验证了 admitted
`observation`、`snapshot_observation` 和有界 `analysis` 状态；Listener Status 返回
`agent_connected_production` 以及五个原始字段族和三个异动事件族。一次有界重放包含
173 条 admitted 事件和 3 条未准入预热状态，昨收/开/高/低分别观测为
16.99/16.44/17.28/16.43。

### 已接入的证券资料请求

`SecurityMetadata` 使用以下 canonical schema：

```text
schema = magic.market.security_metadata.request
data   = {"instruments":[{"exchange":"Shanghai","code":"600396","asset_class":"Equity"}]}
```

腾讯来源覆盖 1..=50 个唯一沪深京股票。名称和 ST 标记来自源快照，板块为显式派生；
来源未证明的上市日期、涨跌停规则及规则版本保持 unavailable，因此该调用可能返回
`admission=ADMITTED` 且 `complete=false`。调用方必须保留字段级质量，不能把空字段补成
默认值。

`SecurityProfiles` 使用相同 instruments JSON，schema 为
`magic.market.security_profiles.request`。TDX 公共协议只覆盖 1..=8 个唯一沪深股票，返回
精确名称、可选财务包上市日和唯一 `公司概况` F10 原始行事实；不推断行业、总股本或
流通股本。F10 没有可信源时间，因此 `source_at` 为空。精确范围与实测证据见
[TDX 公共公司资料准入](tdx-public-security-profile.md)。

## 9. TDX Agent 接口

`TdxAgentService.OpenStream` 只供同仓库 Windows Agent 使用，普通业务系统不要调用。

```text
Windows TDX Agent --client stream--> gRPC Server
Windows TDX Agent <--server commands-- gRPC Server
```

第一条消息必须是 `AgentHello`，后续只能发送有序 Event 或 Heartbeat。服务端返回 Ack、
Stop 或严格类型化的只读 watchlist replacement。该命令只能携带 revision 和规范化股票
身份；协议没有 URL、阈值、下单、撤单或账户命令。

Agent 的 `--heartbeat-interval-ms` 必须为正；服务端的
`--agent-heartbeat-timeout-ms` 必须大于部署使用的心跳间隔。Agent 在没有事件时发送
带当前 generation/cursor 的 Heartbeat。服务端从 Hello 开始对每条后续消息执行该
截止时间；超时会原子移除 Agent session/命令通道并把监听状态改为 disconnected，避免
进程仍在但 monitor 已静默时继续接受 watchlist 命令。

Windows Agent 只启动同目录 `magic-market-monitor-server.exe`，并从同目录、最大
64 KiB 的 `magic-market-monitor-server.args.json` 读取 JSON 字符串数组参数；不搜索
`PATH`，也不接受 helper/TDX/17709 地址覆盖。Agent 到远程服务必须提供服务端 CA、
客户端证书和私钥；只有精确 loopback gRPC 地址允许明文。

## 10. 当前实现状态

- Protobuf/descriptor、68 个 unary RPC、health/capabilities、Bearer auth、远程 mTLS、
  blocking 调用隔离均已实现；
- 事件服务已实现严格 generation/sequence、同 generation 有界 replay、过滤和慢消费者
  显式终止；
- TDX Agent 双向流、空闲心跳、服务端存活截止时间、动态全量 watchlist replacement 和
  Windows 固定 sibling monitor 重启/转发已实现；五类本地终端字段和三类带证据的
  异动 trigger/rearm 进入生产事件流；
- unary registry 对 68 个操作逐项精确登记；除 `EconomicCalendar` 和 `Auctions` 外，每个操作至少有一个证据支持的正式 handler；该日历操作因金十免费日历/API 于 2025-12-01 退役而 fail-closed，竞价操作因妙想自然语言应答表数在单次会话内不稳定而于 2026-09-21 撤回准入，两者均仅保留显式诊断路径；
  除既有 Tencent、Eastmoney、CNInfo、CFETS、FRED、SEC EDGAR、WallstreetCN、Jin10、
  HKEX、THS、State Council、iWencai 与官方 `HithinkFinance` 扶摇 API 外，也可精确选择
  TDX 公共协议、Sina、SSE、SZSE、
  CLS、ThePaper、XinhuaFinance、Yicai、SecuritiesTimes、NBS、PBC 与 WorldBank；
- GlobalNews 的财联社正式选择器为 `Cailianpress`，历史 `Cls` 作为兼容别名保留；
  两者返回的逐条 evidence provider 都必须是 `Cailianpress`；
- `InstrumentNews` 是 append-only 的第 55 个操作，只接受 Sina 已验证的沪深 A 股公司新闻
  合同；请求 schema 为 `magic.market.instrument_news.request`，记录 schema 复用
  `magic.market.news_item`；请求和记录版本均为 2，日期范围必须同时提供 start/end 或同时
  省略，并且必须携带调用方精确 `captured_through`；
- `IndexQuotes`、`IntradayShape`、`T0Evidence`、`OutcomeDailyBars` 和
  `UpperLimitPoolReview` 是 append-only 的第 56..60 个操作。其版本化请求/记录字段见
  [`grpc-derived-products.md`](grpc-derived-products.md)；`IndexQuotes` 已绑定腾讯六指数
  严格 freshness composition，`IntradayShape` 已绑定腾讯完整分钟序列确定性派生，
  `OutcomeDailyBars` 已绑定 TDX-only 精确 through 日线，`UpperLimitPoolReview` 已绑定东财
  同交易日四池原子组合；`T0Evidence` 正式读取 TDX Quote、盘口、日 K 和 5 分钟 K，
  v2 必须接收并逐条原样回显调用方的精确 `requested_at`，返回当前本地 `observed_at`、
  保留四份输入证据并在无公共源时间时保持 `source_at=null`；
- `CurrentAuctionObservations` 是 append-only 的第 61 个操作，只绑定
  `HithinkFinance` 官方扶摇接口。请求显式选择 `live` 或 `final`，保留单一有符号
  `auction_unmatched` 和所有源字段，不构造交易日、Provider 源时刻或买卖方向；
- `EconomicReleaseObservations` 是 append-only 的第 62 个操作，只绑定 Jin10
  当前公开滚动快讯窗口中的结构化 type-1 行。它可以返回完整的零记录窗口，但不声明
  日期范围、当日或未来经济日历完整性；普通新闻发布时间不能构造事件时间；
- `EconomicReleaseSchedule` 是 append-only 的第 63 个操作，只绑定 FRED 官方
  `releases/dates`。它保留 release ID、名称和日期，日期不会被改写为午夜时刻，记录和
  批次 `source_at` 均为空；
- `TradingCalendar` 是 append-only 的第 66 个操作，按年返回 SSE 签入修订的 2026
  交易日向量（242 条）。口径为上证公告〔2025〕45号（2025-12-22）与国务院节假日安排，
  经本地终端逐位交叉验证；`source_at` 携带公告发布时刻（本族特有的前瞻性语义），
  SSE-only、仅 2026、运行时零网络零公式；[修订合同](grpc-trading-calendar.md)；
- `QualifiedTradingFacts` 是 append-only 的第 67 个操作，provider-sourced 观察值：
  `lifecycle`（TDX 元数据 `listed_on` / `listing_state`）与观测快照日 `price_band`
  （腾讯 `MarketStatistics` 源值）。请求上限 50 只、250 日期、500 行，日期必须落在
  SSE 2026 签入修订日历内；`suspension` 无来源，显式请求为 typed `Unsupported`；
  `delisted` 与 `authoritative` 永不产出；任一批次失败即整单失败。
  请求/记录 schema 见[合同文档](grpc-qualified-trading-facts.md)；
- `BoardMemberships` 自 2026-10-18 起有第二个来源 `Eastmoney`：按个股页 `f127/f129/f128`
  返回 `eastmoney:industry|concept|region:<名称>`，必须 `preferred_provider=Eastmoney`；
  空值仍走 Tdx；1..=50 只沪深 A 股；无 `source_at`；北交所显式 Unsupported。
- `BoardConstituents` 自 2026-10-21 起有第二个来源 `Eastmoney`：请求
  `{"board_code":"BK1512","limit":100}`，`board_code` 必须是东财 `BK####`（大小写不敏感，
  可带 `eastmoney:` 前缀），`limit` 为 1..=4000 的源顺序前缀；**必须
  `preferred_provider=Eastmoney`**，默认仍路由 Tdx（`tdx:<category>:<name>` 旧口径不变），
  漏传得到指名错误而不是静默换源。返回 `magic.market.board_membership` 记录：
  `board_code=BK####`、`board_name=<板块名>`、`category=Unknown`（BK 码不携带类别，
  需要类别时用 `BoardFlows(category)` 的 BK 集合映射）、`source_at` 为空、
  证据看 `batch_id`。分页 100，页间 `total` 必须恒定；短读、重复、总数漂移整单失败。
  见[东财板块成分股](eastmoney-board-constituents.md)与
  Gate A 设计（`2026-10-21-eastmoney-board-constituents-gate-a-design.md`，内部设计文档，不随 bundle 交付）。
- `MoneyFlows`、`FundFlowSeries` 已绑定东财公开资金流正式合同，`TechnicalBars` 已绑定
  Tencent 未复权日线正式合同（复用 HistoricalBars 的已验证 `fqkline` 家族；源不提供 MA5/10/20，记录中该三项为 null；2026-10-21 之前走 Baidu，实测 1335 次调用 998 次失败于 HTTP 403）；`PostCloseFlows` 已绑定东财当前交易日 15:35 后的
  本地观察快照；`FuturesDelivery` 已绑定 CFFEX 官方固定交割日历，Baidu
  `HistoricalBars`、`MarketRankings` 仍登记显式 opt-in 诊断 handler；
  EMQuant `HistoricalBars` 已绑定沪深股票显式区间的完成日线生产合同；其 Quote、日内 K、
  盘口和资金流仍只作为显式诊断来源；配置
`EASTMONEY_API_KEY`（兼容别名 `MX_APIKEY`）后，东财妙想 `Auctions` 和
  `MarketBreadth` 登记已准入的窄版生产 handler；其 `FundFlowSeries` 和 `MoneyFlows`
  变体仍是显式诊断，要求 `preferred_provider=EastmoneyMiaoxiang` 且
  `allow_unadmitted=true`；
- 未配置东财妙想 Key 时，`Auctions` 和 `MarketBreadth` 仍在 I/O 前
  `UNIMPLEMENTED`；配置后也只返回源直接给出的部分字段，不用普通 Quote 冒充竞价，
  不把不完整家数统计提升为完整市场宽度；
- `preferred_provider` 非空时必须精确选择已登记来源，不会切源；空值通常选择该操作
  第一个可用登记。`LimitPools` 是唯一的有界例外：只有来源返回明确可重试的 unavailable、
  timeout 或 rate-limit failure 时，服务端才按稳定登记顺序尝试下一个已准入来源；完整空批次
  是 truthful terminal，不会触发切源。所有失败尝试只通过安全、闭合的
  `provider_attempts` 返回，不混合记录或证据；
- 当前 11 条未准入 Provider×operation 路径及可显式选择的准入 operation 路由见
  [`unadmitted-provider-routes.md`](unadmitted-provider-routes.md)。这些路由只表示相同
  operation 下的独立来源，不表示数据集或 Provider 等价；例如 NBS/PBC/WorldBank
  不能重标为 IMF，Hithink 竞价快照也不能用其它响应的日期补齐；
- FRED、SEC EDGAR、iWencai、`HithinkFinance` 和东财妙想还要求对应运行时环境身份；缺失时 capability 保留
  repository admission、但 `runtime_available=false`，请求会在 I/O 前失败。
- EMQuant 日线还要求官方 SDK、激活文件和有效账号权限。权限到期或不足时返回类型化
  unavailable 且无 records，不是 `ADMITTED` 空批次，也不会回退到其他 Provider。
- 2026-08-14 当前实例通过 `SemanticSearch` + `preferred_provider=Iwencai` 实测返回
  10 条 `Report` 记录；Key 只从服务进程环境加载，不进入请求、日志或证据。
- iWencai 的生产 `SemanticSearch` 准入仅覆盖 `Report` 频道。`News`、
  `Announcement`、`General` 在网络调用前返回 `Unsupported`；频道字段出现在请求模型中
  不表示这些频道已获账号授权或仓库准入。

EMQuant 生产日线请求必须使用 `schema=magic.market.historical_bars.request`、
`schema_version=1`、`preferred_provider=EmQuant`、`allow_unadmitted=false`，payload 示例：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600396","asset_class":"Equity"},
  "interval": "Day",
  "start": "2026-08-18",
  "end": "2026-08-20",
  "limit": 5
}
```

生产范围只包含沪深股票、显式 inclusive 起止日期、未复权完成 `csd` 日线且最多 800 条。
省略日期、其他周期、北交所/非股票、未完成当日空字段、部分响应或证据冲突都会整批失败。
响应顶层 `provider=EmQuant` 表示所选 SDK 接入；逐条日线证据保留真实
`provider=Eastmoney`、源日期、观测时间和批次 ID。

官方同花顺扶摇 Provider 的选择器是 `HithinkFinance`，运行时 Key 只从
`HITHINK_FINANCE_API_KEY` 加载。当前正式准入九项 operation，其中八项沿用现有 RPC，另含
`CurrentAuctionObservations`；本次不增加或改写 Protobuf：

| operation | 精确范围 |
| --- | --- |
| `HistoricalBars` | 沪深北六位股票和标准 `.SH`/`.SZ` 指数最长十年、沪深 ETF 最长五年；`Day`、显式 inclusive 起止日期、未复权，完整响应校验后取最新 caller limit |
| `RealtimeQuotes` | 1..=60 个唯一沪深北股票；返回价量额并严格标注顶层 `provider=HithinkFinance`，逐条 `provider=Tonghuashun`、`source_at=null`、`status=Unavailable` |
| `MarketStatistics` | 1..=100 个唯一沪深北股票；只映射 `pe_ttm`、`pe_mrq`、`pb_mrq`，负值和 `null` 保留 |
| `LimitPools` | 显式上海交易日的 `Upper`、`Lower`、`Broken`；取完并校验所有声明页后才应用 limit；`PreviousUpper` 不支持 |
| `Popularity` | 官方 `period=day` 24 小时热股榜，最多 100 条，保留排名、热度、排名变化和响应源时刻 |
| `FinancialStatements` | 1..=8 个唯一 A 股；`Income`/`Balance`/`CashFlow` 最近 20 个季度，逐条保留 `report_date_ms` 源证据和显式 `null` |
| `CorporateActions` | 单只 A 股、可选且不晚于当前上海日期的 inclusive 范围；只映射官方现金/送股每股条款和除权日；源未给批次时间时 `source_at=null` |
| `SecurityMetadata` | 1..=32 个 A 股、标准指数或场内基金；精确身份/名称/币种，未发布的板块/上市日/涨跌停规则保持缺失并标为 `Unavailable` |

Hithink `HistoricalBars` 实际按 caller limit 删行后，批次及外层 `complete=false`；
v1 请求/记录字段保持不变。显式选择 `HithinkFinance` 并使用原请求 schema 的
version 2 可取得一个[观察型覆盖 envelope](grpc-historical-bars-coverage-v2.md)：
保留实际源行数、删行标记、原始响应 body hash 和实际 native echo；未知交易日覆盖、
源穷尽、修订及历史发布时间不作补全。它不是 PIT 或权威覆盖能力。

同花顺行情沿用 `magic.market.realtime_quotes.request` v1。以下脱敏记录展示缺失时间的明确标注；
顶层响应同时返回实际胜出的 `provider=HithinkFinance`：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600396","asset_class":"Equity"},
  "name": null,
  "price": 13.64,
  "previous_close": 13.40,
  "open": 13.45,
  "high": 13.75,
  "low": 13.40,
  "change_percent": {"value":1.79,"unit":"Percent"},
  "volume": 1234.0,
  "amount": 1680000.0,
  "status": "Unavailable",
  "source_at": null,
  "observed_at": "1789453335.543000000",
  "provider": "Tonghuashun",
  "batch_id": "REDACTED_HITHINK_QUOTE_BATCH"
}
```

此外，`Auctions` 已实现同花顺当前最终快照的显式诊断，但不属于上述九项生产准入。
请求必须使用 `schema=magic.market.hithink_current_auctions.request`、
`preferred_provider=HithinkFinance`、`allow_unadmitted=true`：

```json
{"instruments":[{"exchange":"Shanghai","code":"600519","asset_class":"Equity"}]}
```

服务端固定发送 `stage=final`，只接受实测的 `auction_phase=closed`、
`data_status=final` 和完整精确身份。响应中的竞价量单位“手”严格乘 100 写入“股”，成交价、
昨收、涨幅、成交额和量比按源语义映射。实测单一 `auction_unmatched` 可以为负，但源合同没有
定义其符号到 bid/ask 的映射，故只校验为有限值，两个方向字段均保持 `null`。
`auction_phase=closed,data_status=not_ready` 明确返回零 records 的
`provider_unavailable`（`retryable=true`），不会冒充 malformed response 或部分成功。
`data.timestamp` 是响应组装时间，只能写入 `observed_at`；源未提供交易日和
逐条源时刻，因此不得写入 `trading_date` 或 `source_at`，也不能用批次时间、本地时间或其他
Provider 补齐。该诊断不能替代 `magic.market.auctions.request` 的精确日期合同。
其 gRPC 外层固定为 `admission=UNADMITTED`、`complete=false` 并携带 blocker；records
仅供显式诊断消费，不能被客户端提升为生产成功。

2026-08-22 脱敏真实 record 示例（仅替换 `batch_id`）：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600519","asset_class":"Equity"},
  "name": "贵州茅台",
  "matched_price": 1291.5,
  "previous_close": 1291.5,
  "change_percent": {"value":0.0,"unit":"Percent"},
  "matched_quantity": 16700.0,
  "matched_amount": 21568050.0,
  "unmatched_bid_quantity": null,
  "unmatched_ask_quantity": null,
  "volume_ratio": {"value":0.4718,"unit":"Decimal"},
  "status": "Unavailable",
  "source_at": null,
  "observed_at": "unix-ms:1787388432543",
  "provider": "Tonghuashun",
  "batch_id": "HITHINK_AUCTION_REQUEST_ID"
}
```

例如扶摇未复权日线请求使用现有 v1 schema：

```json
{
  "instrument": {"exchange":"Beijing","code":"920403","asset_class":"Equity"},
  "interval": "Day",
  "start": "2026-08-18",
  "end": "2026-08-21",
  "limit": 10
}
```

显式日期涨停池请求为：

```json
{"kind":"Upper","trading_date":"2026-08-21","limit":10}
```

财务三表、公司行动和元数据继续使用现有 v1 业务 JSON：

```json
{"instruments":[{"exchange":"Shanghai","code":"600519","asset_class":"Equity"}],"kind":"Income"}
```

```json
{"instrument":{"exchange":"Shanghai","code":"600519","asset_class":"Equity"},"start":"2025-01-01","end":"2026-08-21"}
```

```json
{"instruments":[
  {"exchange":"Shanghai","code":"600519","asset_class":"Equity"},
  {"exchange":"Shanghai","code":"000300","asset_class":"Index"},
  {"exchange":"Shanghai","code":"510300","asset_class":"Fund"}
]}
```

上述八项现有 RPC 可显式设置 `preferred_provider=HithinkFinance` 和
`allow_unadmitted=false`。`RealtimeQuotes` 未指定 Provider 时会与其他已准入实时行情源并发
竞速，并直接返回首个包含记录的批次；不会混合、补字段或改写来源。响应顶层
`provider=HithinkFinance` 表示官方扶摇接入，当前 Core 记录 evidence 使用
`provider=Tonghuashun`；两者不是跨源拼接。日线逐条 `source_at` 是各自交易日；估值响应
时间只表示本批固定五项指标中的最新有效上游时间，因此只放在批次 provenance，不能复制
成每条估值记录的共同指标时刻。财务记录各自的 `source_at` 是原始
`report_date_ms`；批次时间是最新报告发布日期，不能覆盖较早报告。公司行动端点没有来源
时间，因此批次和逐条 `source_at` 都保持 `null`，不得用除权日或本地时间冒充。
`SecurityMetadata` 返回完整的“身份解析批次”，但记录状态为 `Unavailable`，因为板块、ST、
上市日和涨跌停规则并未由该端点发布。标准指数的 provider-native ticker（实测
`000300.SH` 对应 `1B0300`）不替换 Core 的精确 `thscode` 身份。

扶摇 Key 缺失或到期、认证/权限拒绝、限流、查询拒绝、
上游不可用和响应冲突都返回闭合 typed failure 和零 records，不回退 `magic-ths-rs` 网页源。
扶摇显式代码实时快照已经注册 `HithinkFinance` 正式 handler。它没有逐条 source timestamp，
因此每条 `source_at` 保持 `null` 并以 `status=Unavailable` 标注；可选批次
`data.timestamp` 只作为批次 provenance，不能构造逐条证据。显式选择 Provider 时不回退；
未指定 Provider 时由服务端并发竞速并保留胜出数据源。某个交易所专用 Provider 因请求中
包含其他市场而返回 `InvalidRequest` 时，只记录该次尝试并继续等待其他 Provider；不得用
这个局部拒绝提前终止整场竞速。只有所有候选都将公共请求判为 `InvalidRequest` 时，服务端
才保留原始请求错误分类。
集合竞价当前观测通过独立的 `CurrentAuctionObservations` 注册正式 handler；完整
`Auctions` 映射仍只注册诊断。客户端不得从本地时间或其他 Provider 补齐交易日、
`source_at` 或未匹配方向。

### 交接中易混淆的请求合同

以下 operation 都使用显式 JSON 请求；`{}` 不是它们的版本化默认请求：

- `Announcements` 是单证券合同，版本 1 请求为
  `{"instrument":{...},"start":"YYYY-MM-DD","end":"YYYY-MM-DD","limit":300}`。
  `start`/`end` 可以同时省略，但证券和 limit 必须存在。
- `MarketAnnouncements` 是全市场发现合同，版本 1 请求为
  `{"start":"YYYY-MM-DD","end":"YYYY-MM-DD","limit":300}`。盘后 IPO 催化需要
  “业务日 + 全市场 + 最多 300 条”时应调用它，不能调用 `Announcements` 并发送 `{}`。
  版本 2 使用相同请求字段和 `schema`，将 `schema_version` 设为 2；响应为单条
  `magic.market.market_announcements.coverage` v2 envelope，包含公告、源总数、逐页
  请求/响应 hash、终点和截断证据。版本 1 保持逐公告形状，但有界前缀、caller limit
  截断或等价重复页均明确 `complete=false`。原生查询的零结果不等于全交易所事件
  universe 的权威空结果；详见[公告覆盖合同](grpc-market-announcements-coverage-v2.md)。
- `BlockTrades` 是单证券日期范围合同，版本 1 请求与 `Announcements` 的单证券形状
  相同。调用方的多 code 业务必须拆成有序的逐证券请求并分别保存批次，不得把本地
  `codes/date` hash 当作服务端已接收的 payload。
- `ProviderTopNRankings` 版本 1 请求必须同时包含 `kind`、`trading_date`、`limit` 和
  `filter_identity`。Eastmoney 正式 A 股 filter identity 固定为
  `m:0+t:6+f:!2,m:0+t:13+f:!2,m:0+t:80+f:!2,m:1+t:2+f:!2,m:1+t:23+f:!2,m:0+t:81+s:262144+f:!2`。
  `VolumeRatio` 和 `MainNetInflow` 是两次独立请求、两个独立 batch；只发送日期或把一份
  response 本地拆成两份都不符合当前合同。
- `EconomicCalendar` 的请求形状本来就是 `{"limit":20,"country":null}`，但该 operation
  当前未准入。已发布观测应使用 `EconomicReleaseObservations`；未来日期级日程使用
  `EconomicReleaseSchedule`。`{}` 既不表达业务意图，也不会获得版本化默认值。

`Consensus` 版本 1 只接受 `{"instruments":[...]}`，返回按证券绑定的年度 EPS 汇总；它不
接受或回显“180 日/50 份报告”窗口，也不返回逐报告、评级或目标价。逐报告必须调用
`ResearchReports`（`scope/page/page_size`），目标价必须调用 `TargetPrices`
（`instrument/from/through`），并由客户端保留三份独立 batch 后做有证据的组合。不能从
评级分布反造报告序列。

`BlockTrades` 当前记录保留 Eastmoney 原始 `DEAL_VOLUME` 数值而不做缩放，并保留
`trading_date`、可选 `traded_at`、price/amount/buyer/seller 与逐批 evidence。当前来源没有
被合同证明的稳定成交行 ID，也没有成交类型、实时确认状态或交收期字段；这些值必须标为
不可用。调用方不得把发送时间当成交时间、把 code 当名称、把 f64 强转 u32，或固定填充
Agreed/realtime/NextSession。需要跨重试逐行幂等时，应先发布带真实来源身份的新版本合同，
不能用内容猜测冒充 Provider ID。

### FinancialStatements v2 财务期间合同

`FinancialStatements` 的请求 schema 仍为
`magic.market.financial_statements.request`：

```json
{
  "instruments": [
    {"exchange":"Shanghai","code":"600519","asset_class":"Equity"}
  ],
  "kind": "Income"
}
```

版本 1 继续接受，并返回原冻结记录形状。请求 `schema_version=2` 时，记录 schema 仍为
`magic.market.financial_statement`，记录版本为 2，并追加 Provider 原始期间标签：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600519","asset_class":"Equity"},
  "kind": "Income",
  "report_period": "2026-03-31",
  "fiscal_period": "Q1",
  "announced_on": "2026-04-30",
  "currency": "CNY",
  "lines": [
    {"key":"basic_eps","source_label":"basic_eps","value":20.5,"unit":"CNY/share"}
  ],
  "evidence": {
    "provider": "Tonghuashun",
    "source_at": "unix-ms:1777478400000",
    "observed_at": "1789524224.000000000",
    "batch_id": "REDACTED_HITHINK_FINANCIAL_BATCH"
  }
}
```

`fiscal_period` 仅保留上游原文；不提供该字段的 Provider 返回 `null`。它不能单独证明数值是
累计或单季口径。年度一致预期比较至少必须满足同 issuer、同 fiscal year、实际记录为 `FY`
且单位一致；否则应 typed skip/unavailable，不能仅凭“同一年”生成 Beat/Miss。

### CurrentAuctionObservations 当前竞价窄合同

业务请求 schema 为 `magic.market.current_auction_observations.request`、版本 1：

```json
{
  "instruments": [
    {"exchange":"Shanghai","code":"600519","asset_class":"Equity"}
  ],
  "stage": "live"
}
```

`stage` 必须为 `live` 或 `final`。正常调用使用
`preferred_provider=HithinkFinance`、`allow_unadmitted=false`。记录 schema 是
`magic.market.current_auction_observation`、版本 1。以下示例特意展示“暂无成交价但已有未匹配量”
仍是合法记录：

```json
{
  "instrument": {"exchange":"Shanghai","code":"600519","asset_class":"Equity"},
  "name": "贵州茅台",
  "requested_stage": "live",
  "auction_phase": "matching",
  "data_status": "live",
  "auction_price": null,
  "pre_close_price": 1316.01,
  "auction_pct": null,
  "auction_volume_shares": 0.0,
  "auction_amount": 0.0,
  "auction_unmatched": -321.0,
  "auction_turnover_pct": null,
  "auction_volume_ratio": null,
  "auction_yesterday_ratio_pct": null,
  "float_market_cap": 1653000000000.0,
  "last_price": null,
  "open_price": null,
  "evidence": {
    "provider": "Tonghuashun",
    "source_at": null,
    "observed_at": "unix-ms:1788956044416",
    "batch_id": "REDACTED_HITHINK_AUCTION_BATCH"
  }
}
```

`auction_unmatched` 是源端单一、有符号且单位未公开的 provider-native 数字，不能拆成
`unmatched_bid_quantity`/`unmatched_ask_quantity`。`data.timestamp` 仅是响应组装时间，
只写入 `observed_at`。此合同没有 `trading_date`，批次和逐条 `source_at` 都为空，不能用于
严格源时间新鲜度、历史归档日期证明或完整 Level-2 `Auctions` 判断。
四个比率字段（`auction_pct`、`auction_turnover_pct`、`auction_volume_ratio`、
`auction_yesterday_ratio_pct`）的 wire 形态是 `{"value","unit"}`，不是裸 `f64`；
无值时为 `null`（源未给出不等于 0）。单位：前两者与 `auction_yesterday_ratio_pct` 为
`Percent`，`auction_volume_ratio` 为 `Decimal`。实例如下（成交阶段，非零值）：

```json
{
  "auction_pct": {"value": -0.1066, "unit": "Percent"},
  "auction_turnover_pct": {"value": 0.0027, "unit": "Percent"},
  "auction_volume_ratio": {"value": 0.9385, "unit": "Decimal"},
  "auction_yesterday_ratio_pct": null
}
```

客户端解析必须声明为可选对象或可空对象；把它声明成 `Option<f64>` 会在非空响应上失败。

`auction_volume_ratio` 已是该记录的独立可选字段，单位为 Decimal multiple；调用方把
`CurrentAuctionObservations` 投影成 `TopStock` 时必须原样保留，不能从涨停池记录固定填
`None`，也不能用普通行情或旧 Top-N 跨批补值。

### EconomicReleaseObservations 滚动宏观发布观测

业务请求 schema 为
`magic.market.economic_release_observations.request`、版本 1：

```json
{"limit":20,"country":"中国"}
```

`country` 可省略；有值时按 Provider 原始国家文本精确匹配。`limit` 是完整检查当前
混合快讯窗口后最多返回的条数，不是日历应有条数。正常调用使用
`preferred_provider=Jin10`、`allow_unadmitted=false`。记录 schema 为
`magic.market.economic_release_observation`、版本 1：

```json
{
  "event_id": "202607250001",
  "indicator_id": 950,
  "country": "中国",
  "name": "规模以上工业企业利润",
  "period": "6月",
  "scheduled_at": "2026-07-25T09:30:00+08:00",
  "released_at": "2026-07-25T09:30:01+08:00",
  "previous": "-9.1",
  "consensus": null,
  "actual": "0",
  "revised": null,
  "unit": "%",
  "importance": 3,
  "impact": "1",
  "evidence": {
    "provider": "Jin10",
    "source_at": "2026-07-25 09:30:01",
    "observed_at": "1784943002.000000000",
    "batch_id": "REDACTED_JIN10_RELEASE_BATCH"
  }
}
```

`scheduled_at` 来自结构化 `pub_time`，`released_at` 来自结构化 type-1 行时间；两者
不是从普通新闻正文或 `published_at` 猜测。逐条 evidence 保留 Provider 原始时间字符串，
其时间点必须与规范化 `released_at` 相同。非空批次 `source_at` 等于最新记录的原始
`evidence.source_at`。

当前有效滚动窗口没有 type-1 行时，返回 `ADMITTED`、`complete=true`、`records=[]`、
`source_at=null`。这只证明本次获取的滚动窗口为空，不证明某日、某国家或未来日历为空。
完整 `EconomicCalendar` 继续 fail-closed；客户端不得把两者互换。

### EconomicReleaseSchedule FRED 官方发布日期

业务请求 schema 为 `magic.market.economic_release_schedule.request`、版本 1：

```json
{"start":"2026-09-13","end":"2026-10-13","limit":20}
```

`start`、`end` 为包含端点的 FRED 日期范围，最多覆盖 366 天；`limit` 为 1..=100。
服务端先完整获取并验证 FRED 声明的所有 1000 行分页（最多十页），再按
`release_date`、`release_id` 排序并应用 limit。记录 schema 为
`magic.market.economic_release_schedule_entry`、版本 1：

```json
{
  "release_id": 10,
  "release_name": "Consumer Price Index",
  "release_date": "2026-09-15",
  "release_last_updated": "2026-08-01 09:30:00-05",
  "evidence": {
    "provider": "Fred",
    "source_at": null,
    "observed_at": "1789257600.000000000",
    "batch_id": "REDACTED_FRED_SCHEDULE_BATCH"
  }
}
```

FRED `release_date` 只证明日期，不证明具体发布时间；`release_last_updated` 只保留来源
元数据更新时间标签。客户端不得把任一字段、`observed_at`、本地午夜或新闻发布时间构造为
`source_at`。完整零记录响应只证明本次 FRED 日期范围没有返回日程，不证明全球经济日历为空。

以下特定来源变体不是缺少 gRPC 方法，而是该来源的生产数据合同尚未满足。已有字段通过显式
诊断模式读取，缺失字段保留 `null`，但不会改变下表状态：

| 操作 | 当前阻塞原因 |
| --- | --- |
| `MarketRankings` | 诊断只读取首个有界来源页，并返回来源声明总数；不声称完整市场覆盖或源时间原子性 |
| `FundFlowSeries` / `MoneyFlows`（东财妙想） | 自然语言查询的结果基数、来源方法和串行稳定性仍未完成独立准入；不影响东财公开接口的正式资金流路由 |
| `Auctions`（同花顺扶摇） | 当前最终快照缺少精确交易日、方向化未匹配队列和 Provider 源时刻，只能使用 provider-specific 诊断 schema |

### 相关请求 schema

本节下表中的诊断/新增 operation payload 均为 `schema_version=1`：

| Operation | request schema | record schema |
| --- | --- | --- |
| `TechnicalBars` | `magic.market.technical_bars.request` (`BarsRequest`) | `magic.market.technical_bar` |
| `FundFlowSeries` | `magic.market.fund_flow_series.request` (`FundFlowRequest`) | `magic.market.fund_flow_point` |
| `MoneyFlows` | `magic.market.money_flows.request` (`{"instruments":[...]}`，精确 1 个) | `magic.market.money_flow` |
| `FuturesDelivery` | `magic.market.futures_delivery.request` v2 (`FuturesDeliveryRequest`) | `magic.market.futures_delivery_event` v2; [planned-calendar contract](grpc-futures-delivery-v2.md) |
| `TradingCalendar` | `magic.market.trading_calendar.request` (`{"year":2026,"venue":"Sse"}`) | `magic.market.trading_day`; [revision contract](grpc-trading-calendar.md) |
| `PostCloseFlows` | `magic.market.post_close_flows.request` (`PostCloseFlowRequest`) | `magic.market.post_close_flow` |
| `MarketRankings` | `magic.market.market_rankings.request` (`{"kind":...,"limit":...}`) | `magic.market.market_ranking_diagnostic_entry` |
| `Auctions` / `EastmoneyMiaoxiang` | `magic.market.auctions.request` (`{"instrument":...,"trading_date":"YYYY-MM-DD"}`) | `magic.market.opening_auction_diagnostic` |
| `Auctions` / `HithinkFinance` diagnostic | `magic.market.hithink_current_auctions.request` (`{"instruments":[...]}`) | `magic.market.hithink_current_auction_snapshot` |
| `CurrentAuctionObservations` / `HithinkFinance` | `magic.market.current_auction_observations.request` (`{"instruments":[...],"stage":"live|final"}`) | `magic.market.current_auction_observation` |
| `EconomicReleaseObservations` / `Jin10` | `magic.market.economic_release_observations.request` (`{"limit":20,"country":"中国"}`) | `magic.market.economic_release_observation` |
| `EconomicReleaseSchedule` / `Fred` | `magic.market.economic_release_schedule.request` (`{"start":"YYYY-MM-DD","end":"YYYY-MM-DD","limit":20}`) | `magic.market.economic_release_schedule_entry` |
| `InstitutionalHoldings` / `Eastmoney` | `magic.market.institutional_holdings.request` (`{"report_date":"2026-09-30","holder_types":["social","basic_pension","pension_product"],"cursor":null,"limit":500}`) | `magic.market.institutional_holding`; [contract](grpc-institutional-holdings.md) |
| `MarketBreadth` | `magic.market.market_breadth.request` (`{"source_date":"YYYY-MM-DD"}`) | `magic.market.market_breadth_diagnostic` |

例如技术日 K 诊断的业务 JSON 为：

```json
{"instrument":{"exchange":"Shanghai","code":"600396","asset_class":"Equity"},"interval":"Day","start":null,"end":null,"limit":20}
```

所有未准入诊断的外层 `QueryRequest` 都必须同时设置对应的
`preferred_provider` 和 `allow_unadmitted=true`。MA5/MA10/MA20 及资金流分档等源端未提供的可选字段保持
`null`，调用方不得补零。盘后资金诊断中的 `super_large_net`、`large_net` 以及来源缺失
字段同样保持 `null`；排行诊断同时返回 `reported_universe_size` 与 `fetched_count`，不得
把首个来源页解释为完整市场。

东财妙想资金流诊断必须设置 `preferred_provider=EastmoneyMiaoxiang` 和
`allow_unadmitted=true`。窄版集合竞价与市场宽度已独立准入，应使用同一精确 Provider 和
`allow_unadmitted=false`。服务端启动时检测 Key 只决定处理器是否运行时可用；Key 只放在
服务进程环境，绝不能放入 `QueryRequest`。例如开盘集合竞价请求：

```json
{"instrument":{"exchange":"Shanghai","code":"600396","asset_class":"Equity"},"trading_date":"2026-08-14"}
```

返回记录中 `matched_quantity_shares` 和 `matched_amount_cny` 有源值，其余未证明竞价字段
为 `null`；这是证据边界明确的窄版已准入记录，不宣称完整 Level-2。市场宽度请求为
`{"source_date":"2026-08-14"}`，只消费五个已证明家数；`listed_total`、`coverage` 和
`maximum_source_skew_millis` 保持 `null`。

2026-08-15 当前工作站真实 gRPC 验证：

| Operation | 结果 | 观测摘要 |
| --- | --- | --- |
| `TechnicalBars` | 返回 1 条，`UNADMITTED` | 600396.SH，2026-08-14 未复权日 K，含 MA5/10/20 |
| `MoneyFlows` | 返回 1 条，`UNADMITTED` | 600396.SH，2026-08-14 五档资金净额；未使用 TDX 成交额冒充 |
| `MarketRankings` | 返回 2 条，`UNADMITTED` | 来源声明总数 5554、首屏抓取 100；两条源时间不同，明确非原子 |
| `PostCloseFlows` | 返回 2 条，`UNADMITTED` | 显式请求 2026-08-14；`super_large_net`/`large_net` 为 `null` |
| `FundFlowSeries` | 东财妙想返回记录，`UNADMITTED` | 600396.SH 日级五档净额；服务端有界截断源端多返回日期 |
| `FuturesDelivery` | 历史诊断曾返回 4 条，`UNADMITTED` | 该 2026-07 明文通知探测仅是历史证据；当前正式合同改用 CFFEX 固定官方交割日历 |
| `Auctions` | 东财妙想返回部分记录，`UNADMITTED` | 2026-08-14：开盘竞价成交量 2,951,900 股、成交额 53,665,542 元；其他字段为空 |
| `MarketBreadth` | 东财妙想返回部分记录，`UNADMITTED` | 2026-08-14：上涨 2400、下跌 2970、平盘 170、涨停 64、跌停 13；总数/覆盖率/偏差为空 |

上表是 2026-08-15 的历史诊断证据，不代表当前准入状态。2026-08-17 部署后再次通过
正式 gRPC 路径验证：`TechnicalBars` 由 Baidu 返回 600396.SH 当日未复权日 K 和
MA5/10/20，`MoneyFlows` 与 `FundFlowSeries` 由 Eastmoney 返回 600396.SH 当日及近三日
五档资金净额，三项响应均为 `ADMITTED`。本次本地观察时间变更完成源码与直接
composition 实测后，2026-08-18 更新的部署实例通过远程 mTLS + Bearer 再验证：能力
注册表为 60 项操作、56 项正式准入、4 项阻塞；正式 `T0Evidence` 返回
`complete=true`、`ADMITTED`、当前本地 `+08:00` `observed_at` 和 `source_at=null`。

同日 `PostCloseFlows` 完成 2 次 live 和 3 次串行 load：20/3 条结果均按来源主力净流入
排序，逐条 `source_at` 保持真实且日期为 2026-08-17，批次使用当前本地
`observed_at`，混合源时刻使批次 `source_at=null`。`T0Evidence` 完成 2 次 live 和 3 次
串行读取，每次返回 600396.SH 的 Quote、五档、20 根日 K、20 根 5 分钟 K 和四份输入
证据，结果 `complete=true`、`repository_admitted=true`，当前本地观察时刻带 `+08:00`，
公共源时间仍为 `null`。

跨日后的 2026-08-18 00 时段又通过同一远程正式 `PostCloseFlows` RPC 验证本地时间门：
当天尚未达到 15:35，服务明确拒绝请求并在 Provider I/O 前停止。它没有沿用前一交易日，
也没有把昨日证据冒充今日数据。2026-08-18 的远程成功样本只能在当天 15:35 后重测；
这不影响上一段 2026-08-17 已完成的 2 次 live 与 3 次串行 load 证据。

2026-08-17 的 `plaintext_http_diagnostic` 结果是历史诊断材料，不再描述当前发布合同。
当前 `FuturesDelivery`、`preferred_provider=Cffex` 在 `allow_unadmitted=false` 下正式
准入，读取 CFFEX 固定官方交割日历；客户端不得继续把旧 bundle 中的
`provider_unsupported` 解释为当前服务能力。
2026 年日期仅是规则与假期表推导的**预排**交割日，不是已发生的交割事实。
v1 请求不再接受；具体 v2 字段、证据边界与失败语义见
[FuturesDelivery v2 合同](grpc-futures-delivery-v2.md)。

## 11. gRPC 错误处理

| gRPC code | 调用方行为 |
| --- | --- |
| `INVALID_ARGUMENT` | 修正请求/schema/cursor，不自动重试 |
| `UNAUTHENTICATED` | 刷新或更换凭据 |
| `PERMISSION_DENIED` | 停止该能力调用并联系授权方 |
| `UNIMPLEMENTED` | 能力未准入或不支持，不重试 |
| `RESOURCE_EXHAUSTED` | 按服务端策略退避；流消费者需记录 gap |
| `DEADLINE_EXCEEDED` | 有界退避重试，保留原 request_id |
| `UNAVAILABLE` | 有界指数退避，重新检查 health/capabilities |
| `FAILED_PRECONDITION` | 数据完整性/连续性失败，不能当空成功 |
| `INTERNAL` | 记录 request_id，停止无界重试 |

服务端把安全的 Protobuf `ErrorDetail` 编码在 trailing metadata
`magic-error-detail-bin` 中：request ID、operation、Provider、reason code、retryable、
admission，以及可选的 `evidence_code`、`evidence_field`、`record_index`。有序路由失败还
携带最多 16 个 `provider_attempts`，每项只有 ordinal、Provider、closed outcome/reason
code、retryable、terminal 和该臂自己的缺价名单 `instruments`；上游自由文本、URL、响应体
与凭据永不进入该数组。

`provider_attempts` 使用以下闭合合同：

- `ordinal` 从 1 开始、严格连续且不得重复；数组顺序就是实际尝试顺序，长度为 1..=16。
  服务端内部若产生 17 项或更多，整份 trace 返回安全 `INTERNAL/internal` 且 attempts 为空，
  不截断为前 16 项。
- `provider` 必须逐字匹配同一端点 `GetCapabilities` 中公布的 Provider identity，长度最多
  64、无控制字符；客户端不得把未知字符串升级为可信 Provider。
- `outcome=selected` 只允许 `reason_code=selected,retryable=false,terminal=false`。
- `outcome=rejected` 只允许 `retryable=false,terminal=false`，reason 必须属于
  `authentication_rejected`、`query_rejected`、`response_invalid`、`no_last_traded_price`、
  `invalid_request`、
  `unsupported`、`unauthenticated`、`permission_denied`、`provider_route_exhausted`、
  `provider_route_stopped`、`source_precondition`、`invalid_evidence`、`internal`、
  `transport`、`timeout`、`rate_limited`、`no_data`、`protocol`、`quality`、`evidence`、
  `provider`。
- `outcome=failed` 时，`transport`、`timeout`、`rate_limited`、`unavailable`、
  `provider_busy`、`worker_unavailable` 必须为 `retryable=true`；`invalid_request`、
  `unsupported`、`no_data`、`protocol`、`quality`、`evidence`、`provider` 必须为
  `retryable=false`。`terminal` 表示该尝试是否令路由停止，与 retryable 独立，因此 failed
  的四种布尔组合均可能合法。

任一未知 outcome/reason、空数组、序号缺口/重复或非法布尔组合都不能进入重试/恢复决策。
客户端可以保留受限原始 bytes 供审计，但必须把 attempts 解释状态标为 unsupported。安全的
JSON 投影示例（真实 wire 位于 `magic-error-detail-bin`）如下：

```json
{
  "request_id": "REDACTED_REQUEST",
  "operation": "RealtimeQuotes",
  "reason_code": "provider_route_exhausted",
  "retryable": false,
  "instruments": [],
  "provider_attempts": [
    {"ordinal":1,"provider":"Sina","outcome":"rejected","reason_code":"no_last_traded_price","retryable":false,"terminal":false,"instruments":["600519"]},
    {"ordinal":2,"provider":"Tencent","outcome":"rejected","reason_code":"no_last_traded_price","retryable":false,"terminal":false,"instruments":["000016"]}
  ]
}
```

`instruments` 分两层，都是按请求顺序去重、不带交易所后缀，且禁止截断：

- 单 Provider 失败：`ErrorDetail.instruments`（字段 12）在
  `reason_code=no_last_traded_price` 时非空，message 正文与加字段前逐字节一致。
- 多 Provider 路由失败：`ErrorDetail.instruments` 固定为空；每个
  `ProviderAttemptDetail.instruments`（字段 7）只携带该臂报出的缺价代码，非空仅当该 attempt
  的 `reason_code=no_last_traded_price`。各臂不合并、不互相代表，也不把最终臂的名单提升到
  顶层。

其它失败保持空列表，批次不会部分发布。每份名单受请求的 1..=60 个唯一代码约束。
证据拒绝固定使用 `reason_code=invalid_evidence`、`retryable=false`。GlobalNews 可用
`record_index` 定位被拒记录；Consensus 使用安全的结构化字段路径标识 Provider 响应中
发生冲突的 identity、年度、机构数、最小/均值/最大值或表结构，不回传敏感原文。
Provider 失败使用闭合的 `provider_authentication_rejected`、`provider_rate_limited`、
`provider_unavailable`、`external_query_rejected` 或 `provider_response_invalid`，保留安全
Provider 身份和确定的 retryable 标志。CLS 的原始 HTTP status、`errno`/`errmsg` 或解析
类别只进入服务端受限结构化日志，不进入 gRPC message 或 detail。
`records=[]` 或策略侧“扫描到 0 候选”只有在该策略声明的全部必需数据族都返回已准入、完整
或 verified-empty 时，才可解释为没有机会。任一 MoneyFlow、完成日线、T0Evidence 或其他
必需输入为 unavailable、partial、stale、UNADMITTED 或失败时，客户端必须记录
`incomplete_inputs`，不能把零候选提升为市场结论。
生产 stderr 日志以 `ts=<UTC RFC3339> level=<...> target=<...> event=<...>` 开头；TDX
兼容日志保留 `[E/W/I/D]` 级别标记并在其前面增加相同 UTC RFC3339 时间戳。成功行情轮询
和成功 unary 请求不逐条写日志，避免同步 I/O 进入热路径。
该自定义 detail 不占用标准 `grpc-status-details-bin`，因此 grpcurl 等标准客户端不会把
它误解为 `google.rpc.Status`。调用方不得依赖自然语言 message 做程序分支。

client-bundle `2026-08-19.2` 起，`manifest.sha256` 固定使用 ASCII+LF。Linux 可在
bundle 根目录运行 `sha256sum -c manifest.sha256`，macOS 可运行
`shasum -a 256 -c manifest.sha256`；两条命令不得要求调用方先转换换行符。
`2026-08-20.1` 修正 InstrumentNews 的合法 cutoff-empty 分类；protobuf wire 字段未变化。
`2026-08-22.1` 加入官方 `HithinkFinance` 四项生产 handler 和 EMQuant 正式日线；仍不改变
protobuf wire 字段，精确来源提交写入同一 bundle 的 `bundle-metadata.json`。
`2026-08-22.2` 把 `HithinkFinance` 扩展为七项生产 operation：日线新增标准指数/ETF，
并新增财务三表、公司行动和证券元数据；同时增加 provider-specific 当前最终集合竞价诊断，
不伪造交易日、`source_at` 或未匹配方向。该版本还修正财务 `data.timestamp` 与逐条发布日期
证据、指数 provider-native ticker 及炸板 `open_times=null` 语义，protobuf wire 字段仍未变化。
`2026-08-24.2` 同步当前 10 条未准入 Provider×operation 注册，保留 Jin10 日历与证券时报
新闻的显式 fail-closed 诊断，并把 TDX E2001..E2006 连接类错误稳定分类为可重试的
`provider_unavailable`。同版还允许 Sina InstrumentNews 的合法跨页时间窗口重叠：逐页端点仍须
单调不前移，合并结果在 cutoff 前按原始发布时间稳定排序；冲突重复或窗口整体前移仍整批
拒绝。TDX 失败连接会从池中移除，同一请求的重试不会重复选择已经失败的公共节点。
TDX 日内 K 线还会排除上游唯一、最新、同日且受限的未完成占位行
（包括午休前出现的 `13:00` 标签），并从同一 TDX 源补取一条更早的真实完成 K 线；不会
重写时间，也不会容忍多条、跨日、越界或无效未来行。Eastmoney 滚动财经页返回的官方
`fund.eastmoney.com/a/<纯数字>.html` 元数据已加入精确 allowlist，仍不抓取文章正文，也不
接受任意其它子域或后缀伪装。bundle 同时收录本文直接引用的 TDX
SecurityProfiles 与未准入路由合同，所有文件由同一 LF `manifest.sha256` 覆盖；protobuf wire
字段仍未变化。

`2026-08-27.1` 将 `T0Evidence` 升级到 v2 并要求 `requested_at`，在 Health 增加运行构建
身份，在安全错误 detail 增加完整有序 provider attempts。旧 T0 v1 请求明确拒绝，不由
服务端默认 capture 时刻。
`2026-08-27.2` 按深交所正式代码区间将 CLS `sz302132` 等 `300000..=309799` 关联身份识别
为创业板股票；`309800..=309999` 存托凭证仍因无对应 Core 资产类别而 fail-closed。
`2026-08-27.3` 将东财公开日级 `MoneyFlows` 固定到同一 Provider 的官方
`push2delay.eastmoney.com/api/qt/stock/fflow/kline/get?klt=101` 合同，规避主机在当前网络中
缺少 TLS `close_notify` 导致的严格传输拒绝；不跨 Provider 补值，也不降低 TLS 校验。
`2026-09-09.1` 追加第 61 个 `CurrentAuctionObservations` RPC，正式发布同花顺扶摇
`live`/`final` 当前竞价窄合同。该版本保留单一 `auction_unmatched` 原值和响应观察时间，
明确不构造交易日、Provider 源时刻或买卖方向；完整 `Auctions` 准入状态不变。
`2026-09-12.1` 追加第 62 个 `EconomicReleaseObservations` RPC，正式发布 Jin10 当前
公开滚动窗口中的结构化 type-1 宏观发布观测。空窗口是合法完整结果，但不代表日历为空；
`EconomicCalendar` 准入状态不变。
`2026-09-13.1` 追加第 63 个 `EconomicReleaseSchedule` RPC，正式发布 FRED 官方日期级
发布日程。该版本不构造具体发布时间或 `source_at`，完整 `EconomicCalendar` 准入状态不变。
`2026-09-15.1` 将官方 `HithinkFinance` 价量快照注册到现有 `RealtimeQuotes`，并将未指定
Provider 的实时行情路由改为有界并发竞速：首个非空结果胜出，顶层与逐条来源保持真实；
同花顺缺失的逐条 `source_at` 明确保留为 `null`，不使用批次或本地时间补造。
`2026-09-16.1` 为 `FinancialStatements` 增加可选 schema version 2，逐条保留 Provider
原始 `fiscal_period`；版本 1 仍接受且记录形状不变。本版同时明确公告、ProviderTopN、
经济发布、Consensus 与大宗交易的真实请求/能力边界，禁止把客户端本地意图冒充 wire。
`2026-09-17.1` 闭合 `provider_attempts` 的 Provider/outcome/reason/ordinal/布尔组合合同，
超过 16 项时整体安全拒绝而不截断；bundle metadata 可携带与真实 Health 完全对应的
deployment build identity 及两个 SHA-256 的精确哈希口径。
`2026-09-22.1` 把 `HithinkFinance` 被拒绝的 HTTP status 按状态分类：`401`/`403` 为
`PERMISSION_DENIED`/`provider_authentication_rejected`（不重试），`429` 为
`RESOURCE_EXHAUSTED`/`provider_rate_limited`（重试），`5xx` 保持
`UNAVAILABLE`/`provider_unavailable`（重试），其余状态为
`FAILED_PRECONDITION`/`external_query_rejected`（不重试）。此前这些状态一律上报为
`provider_unavailable`，把限流与源端故障混为一谈。闭合 reason code 集合不变，仍在集合内的
`provider_attempts` reason 随之改变（`rate_limited`、`authentication_rejected`、
`query_rejected`）；Fuyao 在信封内的 `2001`/`2003`、`4001`、`1001..1004`、`3001`、`3004`、
`3002`、`5001..5003` 分类与准入状态均不变，protobuf wire 字段未变化。

## 12. 客户端代码生成

### Python

```bash
python -m grpc_tools.protoc \
  -I crates/magic-market-grpc-contracts/proto \
  --python_out generated \
  --grpc_python_out generated \
  crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto
```

### Go

```bash
protoc \
  -I crates/magic-market-grpc-contracts/proto \
  --go_out generated --go_opt=paths=source_relative \
  --go-grpc_out generated --go-grpc_opt=paths=source_relative \
  crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto
```

Go 项目正式接入前可在自己的 Proto 镜像中补 `go_package` 映射，但不得修改字段号、
枚举值或 service/method 名称。

### Rust

使用 `tonic-prost-build` 编译同一 Proto，或直接依赖同版本
`magic-market-grpc-contracts` crate。禁止从服务端内部 crate 引用业务实现。

## 13. 联调检查表

- [ ] Proto 文件摘要与服务端发布版本一致。
- [ ] `protocol_version=1`，request_id 非空且可检索。
- [ ] 启动先调用 GetHealth 和 GetCapabilities。
- [ ] 比较 GetHealth.build_identity 与本次 bundle/发布制品的 descriptor 和二进制摘要。
- [ ] 远程连接验证 TLS hostname 和 CA。
- [ ] Authorization 只在 metadata 中注入。
- [ ] 为 unary 和 stream 分别设置客户端 deadline/keepalive。
- [ ] 不把 UNADMITTED、partial、缺 source_at 当作生产成功。
- [ ] 持久化 TDX generation/sequence，并处理 gap/reset。
- [ ] 对 RESOURCE_EXHAUSTED/UNAVAILABLE 使用有界退避。
- [ ] 采集 GetHealth/GetListenerStatus 聚合指标并按进程重启重置处理。
- [ ] 日志不输出 Token、完整敏感 payload 或上游凭据。

## 14. 服务端发布时需要交付给对接方

发布者使用 `tools/docs/build_client_bundle.ps1` 从同一工作树复制 `market.proto`、本文、
`grpc-derived-products.md`、`tdx-public-security-profile.md` 和
`unadmitted-provider-routes.md`。脚本拒绝 MarketDataService RPC 数不是 65 的 proto、拒绝
bundle 内任一 Markdown 相对链接缺失，并生成 `bundle-metadata.json` 与
`manifest.sha256`；对接方必须同时校验 bundle version、source commit 和文件摘要，不能
混用不同提交的“最新版”文件。

1. `market.proto` 和 descriptor set 摘要；
2. 服务地址、TLS CA、认证材料；
3. 服务端消息/并发/流/重放限制；
4. 已准入 capability 快照与精确 scope；
5. 每个已启用方法的 canonical request/record schema fixture；
6. TDX 各原始/异动 family 的独立 admission 状态；
7. 版本升级和字段废弃通知周期。

## 15. 官方发布列表与原文（2026-10-01）

`OfficialPublications=64`、`OfficialPublication=65` 追加到 v1，不改变原有编号。
client-bundle `2026-10-01.1` 发布两个独立的 v1 原生证据合同。
`preferred_provider` 精确选择 `Nbs`、`Pbc`、`Ndrc`、`Mof`、`Miit`、`Mofcom`、
`Nea` 或 `Csrc`；默认 `Nbs`。这些名称区分大小写，表示原站机构。
`Gacc` 在 GetCapabilities 中禁用，`allow_unadmitted=true` 也不会开放它。

列表请求 schema 为 `magic.market.official_publications.request`，schema_version=1：

```json
{"limit":5}
```

limit 范围 1..20，无历史翻页或调用方自定义列表 URL。返回一条
`magic.market.official_publication_listing` v1 envelope，含 `source`、
`listing_url`、实际 `response_url`、`observed_at`、`response_sha256`、
整页验证数 `source_rows` 和按 limit 选择的 `items`。每个 item 含原始标题、
canonical_url、published_date、publication_label、precision 与 publication_label_origin。

原文请求 schema 为 `magic.market.official_publication.request`，schema_version=1：

```json
{"url":"https://www.stats.gov.cn/sj/zxfb/202609/t20260930_1965449.html"}
```

URL 须来自所选来源允许的精确 HTTPS 原文路径；此示例需选择 Nbs，实际调用应取当前
列表的 canonical_url。返回一条 `magic.market.official_publication` v1 envelope，
保留 `source`、canonical_url、原始 title、content、published_date、publication_label、
precision、publication_label_origin、observed_at 和原始响应字节的 response_sha256。
未知请求字段、超范围 limit、错误来源或不安全 URL 显式失败。

两个方法均保持 QueryResponse.source_at 为空，日期/分钟/秒标签不证明时区或精确
instant。`complete=true` 仅证明本次有界响应通过完整验证，不代表全部政策或新闻。
每次 batch_id 绑定完整返回 envelope；列表、原文及不同来源是独立查询。
同一服务 registry 的两个方法共用每源请求门，起始间隔至少一秒。

准入范围分别为统计局最新发布、央行沟通交流、发改委新闻发布、财政部综合司政策发布、
工信部部领导活动、商务部日常新闻发布、能源局顶部十条局工作动态窗口及证监会要闻
聚合页（含同域领导活动）。不承诺整站政策栏目、附件/PDF、历史或全文检索。
失败使用现有 typed gRPC error；429 可重试、源协议/证据错误不可重试，不跨源替换。

服务注册查询 handler；定时采集另由显式启动的 `official-news-collector` 程序执行。
它串行遍历八源，每轮完成后默认等待 300 秒，把独立成功 envelope 和失败追加为
NDJSON，不创建 OS 任务或变更运行中的服务。部署后的 capability/build identity 必须
与交付连接包重新核对。

## 16. 交易日资格事实（QualifiedTradingFacts，op 67，2026-10-17）

`QualifiedTradingFacts` 是 append-only 的第 67 个操作，provider-sourced 观察值合同：
`lifecycle` 来自 TDX 安全元数据（`listed_on`、派生 `listing_state`），观测快照日
`price_band` 来自腾讯 `MarketStatistics` 的源值；`suspension` 无准入来源，显式请求为
typed `Unsupported`（`UNIMPLEMENTED` / `reason_code=capability_unadmitted`）。
请求 schema `magic.market.qualified_trading_facts.request` v1；记录 schema
`magic.market.qualified_trading_fact` v1。完整字段、排序、失败语义与边界见
[`grpc-qualified-trading-facts.md`](grpc-qualified-trading-facts.md)。本操作在 proto 中
已登记；部署后由 `GetCapabilities` 返回 `Composition` provider scope，客户端 bundle
需随 `contract_sha256` 变更重新生成并重钉。


## 17. 机构持仓（InstitutionalHoldings，op 68，2026-12-07）

`InstitutionalHoldings` 是 append-only 的第 68 个操作，按季度末返回社保基金、基本养老保险
基金与养老金产品在前十大流通股东中的持仓行。仅 A 股（SH/SZ/BJ 920），B 股 200/201/900
显式排除；`rank` 只返回 1..10；`update_date` 取公司 `NOTICE_DATE`，`source_at` 取来源
`UPDATE_DATE 00:00:00+08:00`；PIT 键为 `(instrument, report_date, rank, holder_name)`。
请求 schema `magic.market.institutional_holdings.request` v1；记录 schema
`magic.market.institutional_holding` v1。完整字段、分类规则、分页与失败语义见
[`grpc-institutional-holdings.md`](grpc-institutional-holdings.md)。本操作在 proto 中
已登记；部署后由 `GetCapabilities` 返回 `Eastmoney` provider scope，客户端 bundle 需随
`contract_sha256` 变更重新生成并重钉。

# magic-market-data-rs

面向中国证券市场的只读 Rust 数据基础设施。项目把不同数据源转换为统一的强类型合同，
通过 Rust API 和版本化 gRPC 对外提供行情、资讯、宏观数据、市场事件及 TDX 本地终端
观测。

项目优先保证数据身份、单位、时间和来源证据正确。缺失、过期、部分响应或未通过验收的
能力会明确失败或标记为 `UNADMITTED`，不会用零值、缓存、另一数据源或推测字段补齐。

## 能做什么

- 获取实时行情、K 线、分时、逐笔、五档、证券元数据、财务与公司行动等标准化数据。
- 接入 TDX、Tencent、Sina、Eastmoney、CNInfo、THS、交易所及多种新闻、宏观数据源。
- 提供八个国内官方机构的当前发布列表与同域原文，并保留真实日期标签、正文及响应证据；
  可显式启动定时采集程序，将逐源成功和失败追加到 NDJSON 日志。
- 提供 Jin10 当前公开快讯窗口内的结构化宏观发布观测；空窗口是合法结果，但不冒充
  某日完整的 CPI、PMI、非农或利率决议日历。
- 使用 Router 做有界顺序切源；未指定 Provider 的实时行情在 Service 层并发竞速，
  保留每次尝试和最终来源。
- 通过 `magic.market.v1` gRPC 查询数据、读取能力状态、订阅事件和执行有界重放。
- 在 Windows 自动发现当前用户会话中的通达信客户端，通过固定本机 TQ-Local 只读接口
  获取价格、累计成交量和累计成交额。
- Sina 集合竞价未成交时的 `0.000` 现价不会否决同包五档；竞价挂单量能使用现有
  `OrderBooks(provider=Sina)`，不伪造成交价，也不把五档冒充完整 Level-2 `Auctions`。
- 通过 gRPC 动态替换 TDX 监控列表，标的格式为
  `EQUITY:SH|SZ|BJ:NNNNNN`。
- 提供价格、成交额、成交量的确定性异动计算和事件合同；只有显式版本化规则产生的
  trigger/rearm `AnomalyEvent` 才是生产事件，预热、冷却和 reset 仍是状态消息。
- 提供指数行情、分时形态、TDX 四族 T0 证据、结果日线和涨停池复盘等组合数据产品；
  盘后资金流可按当前本地观察时刻读取，每项能力独立准入。
- 提供同花顺扶摇 `live`/`final` 当前竞价观测，保留单一有符号未匹配量和响应观察时间，
  不伪造交易日、源时间或买卖方向。
- 提供东财单响应的有界市场排名快照，以及妙想单响应的全 A 宽度和开盘竞价窄合同；
  排名不冒充完整市场分页，竞价的 Level-2 专属字段保持空值，妙想能力需要运行时 Key。
- 提供版本化的 2026 CFFEX IF/IH/IC/IM 月度交割日历；正式调用使用仓库内固定表，
  schema v2 明确标记为计划交割日（`Planned`），不冒充已确认交割公告；
  不依赖运行时明文 HTTP，也不会用日期公式扩展到其他年份。
- 通过官方 EMQuant/Choice SDK 提供沪深股票的显式日期范围、未复权完成日线；权限到期、
  当日字段未完成或 SDK 不可用时返回无 records 的类型化失败，不填零、不回退旧数据。
- 通过官方同花顺扶摇 Financial API 提供沪深北股票、标准指数和 ETF 的未复权完成日线，
  以及估值子集、显式日期涨停/跌停/炸板池、当前热股榜、A 股财务三表、现金/送股公司行动
  和字段级可用性明确的证券元数据及实时价量快照；行情缺少逐条源时间时明确保留
  `source_at=null`/`status=Unavailable`。Key 缺失、到期或无权限时返回类型化失败。
- 为每条记录保留 Provider、批次、源时间（源能够证明时）、本地观测时间、质量状态和
  完整性证据。

精确到数据族和 Provider 的当前状态以
[准入注册表](docs/integrations/admissions.tsv) 为准；gRPC 请求与响应见
[外部对接文档](docs/integrations/grpc-external-api.md)。当前 11 条未准入
Provider×operation 路径、已发现的官方接口及显式替代范围见
[未准入路径与显式替代矩阵](docs/integrations/unadmitted-provider-routes.md)。

## gRPC 新闻证据合同

`GlobalNews` 的每条 `records[].data` 都携带自己的 `evidence.provider`、原始
`evidence.source_at`、`evidence.observed_at` 和 `evidence.batch_id`。批次
`QueryResponse.source_at` 只表示最新记录的来源时间，不能用来构造或覆盖逐条 evidence。
记录 evidence 缺失、混批或与 `published_at` 冲突时，整批以类型化
`invalid_evidence` 拒绝，不返回部分成功。

`InstrumentNews` schema v2 使用调用方给出的精确 RFC3339 `captured_through`。服务端先
校验完整 Sina 上游批次，再过滤晚于截止时刻的记录；合法 cutoff-empty 返回
`ADMITTED`、`complete=true` 和空 records，保留真实 `batch_id`/`observed_at`，且不伪造
批次 `source_at`。无法证明的空批次和错误 evidence 仍然 fail-closed。

`GlobalNews` schema v3 在 v2 之上接受可选的 `captured_through`（v2 请求原样继续受理）：
present 时同样先校验完整批次、再过滤晚于截止时刻的记录；cutoff-empty 返回 `complete=true`、
空 records、保留真实 `batch_id`/`observed_at`；记录与证据 schema 不变。

`SecurityProfiles` 记录 schema v2 起以 `UnverifiedShareCount`（`source_value` + `unit: ProviderNative`）携带财务包股本；**单位未验证，不得用于市值、换手率或股本比例计算**。`LimitPools` 记录 schema v2 起携带源端 `is_st` 真值（无源值时 null，绝不从名称推导）。

Rust 组合层提供有界[资讯候选检索](crates/magic-market-composition/src/content_discovery.rs)：
可在已准入的最新新闻窗口中用实体别名组筛选科技报道，或在巨潮公告的单日/单证券日期
窗口中筛选 14 类公告候选，包括年报、半年报、业绩预告、增减持、回购股份减持、
发行融资、控制权变更、股份转让、质押/解除、冻结/解冻、回购、激励及员工持股。
示例命令：

```text
cargo run -p magic-market-composition --example content_discovery -- news "NVIDIA|英伟达" "Rubin|鲁宾"
cargo run -p magic-market-composition --example content_discovery -- issuer SH 600519 2025-01-01 2025-12-31 annual
cargo run -p magic-market-composition --example content_discovery -- issuer SZ 000001 2026-01-01 2026-09-30 shareholder-increase
```

它保留逐源失败和原始记录，不保证 Rubin/Muse 历史新闻已被当前滚动窗口收录，也不把标题
命中当作已核实的财务事件或数值。合法的不完整公告前缀仍可检查，成功来源的
`source_complete` 保留原批次质量；“已检查”不代表历史或全市场完整。
iWencai 只有 `Report` 频道通过正式准入，其它频道
会在 HTTP 前明确拒绝；外部科技垂直来源和统一 gRPC 历史检索仍需独立准入与版本化合同。

### 国内官方发布

[国内官方发布原文](docs/integrations/official-domestic-publications.md)同时提供 Rust API 和
统一 gRPC 接口。当前正式准入限于以下栏目，读取当前一页及列表对应的同域 HTML 正文：

| `preferred_provider` | 发布机构 | 已准入范围 |
| --- | --- | --- |
| `Nbs` | 国家统计局 | 最新发布 |
| `Pbc` | 中国人民银行 | 沟通交流 |
| `Ndrc` | 国家发展改革委 | 新闻发布 |
| `Mof` | 财政部 | 综合司政策发布 |
| `Miit` | 工业和信息化部 | 部领导活动 |
| `Mofcom` | 商务部 | 日常新闻发布 |
| `Nea` | 国家能源局 | 新闻中心两个各五条的局工作动态窗口 |
| `Csrc` | 中国证监会 | 要闻聚合页及其中同域领导活动原文 |

`OfficialPublications` 返回列表，`OfficialPublication` 读取原文，请求与记录 schema 均为
v1。来源名称区分大小写，未指定时默认 `Nbs`；列表 `limit` 为 1–20。接口保留日期、
分钟或秒级的来源标签及标签位置，不推断时区或补成精确时刻，`QueryResponse.source_at`
保持为空。海关 `Gacc` 尚未准入；这些栏目不代表机构全站、全部政策或完整历史覆盖。

### 2026-10-01 部署记录与客户端

2026-10-01 的 Windows 工作站服务已更新。实际 mTLS + Bearer 端点验证通过了八源各一次
列表及原文读取，共 16 次请求；现有 `GlobalNews` v2 和 `FuturesDelivery` v2 兼容性也已
验证。当前客户端 bundle 为 `2026-10-01.3`，包含 65 个 RPC，其中 63 个操作有正式准入且
可用的 handler。定时采集器尚未常驻；这次部署验证的是按需调用。
[部署记录](docs/evidence/2026-10-01-official-publication-service-deployment.md)保留构建身份、
探针结果和回滚证据。运行二进制绑定构建时的本地不可变源码快照；后续提交源码不会
改变该二进制的 `source_revision`。

完整逐条 evidence、空批次、失败分类和各操作版本以
[gRPC 外部对接文档](docs/integrations/grpc-external-api.md)为准。
`FinancialStatements` 支持 v2 的 Provider 原始 `fiscal_period`，同时保留 v1 投影；
[期货交割 v2](docs/integrations/grpc-futures-delivery-v2.md)需要显式指定 2026 年及 1–12 月。
### 2026-10-15 部署记录与客户端

2026-10-15 晚完成批次部署：`ce7cb59`（AI 数据层 8 个提交：TDX 层修复与降级广播、准入台账、
新闻五源、主数据、交易日历）。服务已切换并验证：GetHealth 四字段为 0.2.0 /
`ce7cb590584c14fe90b87427704d337ac7eb2c69` / `dba66a27…`（proto 新增第 66 个 RPC，
contract_sha256 变更）/ `19ccc893…`；TradingCalendar 实测 242 条、RealtimeQuotes 正常。
同批交付新 client bundle `2026-10-15.1`（66 RPC；含 `TradingCalendar` 合同文档与
`provider-coverage-index.md`）至 Mac 侧 client-bundle，对端需替换 `external_v1_current`
并按新四字段重新钉定后才恢复准入。

### 2026-10-16 部署记录与客户端

2026-10-16 上午完成修复部署：`8523c1e`（TDX 文件类路径故障转移——板块族 / `ConceptHits` /
`SecurityProfiles` 不再钉死单台主机 `180.153.18.170`，改为在内置已验证服务器池
`PRIMARY_SERVERS` 内按序故障转移，仅连接级故障切换；wire 合同零变化）。服务已切换并验证：
GetHealth 四字段为 0.2.0 / `8523c1edb4ae4710f727b27b79026240e9cf47a6` / `dba66a27…`（不变）/
`c156c241…`；数据探针 BoardDirectory 153 条、SecurityProfiles 含"公司概况"节、RealtimeQuotes 与
ConceptHits 正常；monitor-server / tdx-agent / native-bridge 三个二进制哈希未变。同批交付新
client bundle `2026-10-16.1`（66 RPC，公开内容与 `2026-10-15.1` 相同，仅身份元数据更新）
至 Mac 侧 client-bundle；对端替换 `external_v1_current` 并按新四字段重新钉定后才恢复准入。
回滚配方：`stop.ps1` → `bin` 与 `bin.backup-19ccc893` 互换 → `start.ps1`。

### 2026-10-18 部署记录与客户端

2026-10-18 晚完成 D3 批次部署：`e2319f5`（`BoardMemberships` 增加 Eastmoney 第二来源，
按个股页 `f127/f129/f128` 返回 `eastmoney:industry|concept|region:<名称>`；需
`preferred_provider=Eastmoney` 显式选择，空值仍走 Tdx；proto 无变化）。服务已切换并验证：
GetHealth 四字段为 0.2.0 / `e2319f56357e8ce86e9eed9be2acf234dc5f9461` / `dba66a27…` 之后的
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/ 
`bdcada24b8d266ca62bab154ea27231e932f943c82f4351f3be6d1ccf2c29769`；线上
`BoardMemberships(preferred_provider=Eastmoney)` 对 600519/000338/600396 返回行业/概念/地域
记录（`source_at=null`）。`GetCapabilities` 现在返回两条 `BoardMemberships` 能力，按
provider 区分。同批交付 client bundle `2026-10-18.1`（67 RPC，公开内容仅有
`grpc-external-api.md` 的行为说明变化）至 Mac 侧 client-bundle；对端替换
`external_v1_current` 并按新四字段重新钉定后才恢复准入。回滚配方：`stop.ps1` →
`bin` 与 `bin.backup-0fa12108` 互换 → `start.ps1`。

### 2026-10-19 部署记录：竞价 phase=matched 修复

2026-10-19 早盘修复并部署 `56fba28`：`CurrentAuctionObservations`（op 61）此前只接受
`auction_phase=closed`，而 Fuyao 在 09:25 撮合后先返回 `phase=matched`、`status=final`，
导致观察池 09:25–09:30 的 `stage=final` 整批失败。现在 `matched` 与 `closed` 都接受，
`matching` + `final` 仍整批拒绝。proto 与 `contract_sha256` 未变；行为变更只在二进制。

实测：09:27 直连 Fuyao 返回 `phase=matched`、`status=final`、600519/000001 两行；09:38 经
gRPC op 61 返回 `complete=true`、两行、`phase=closed`、`source_at=null`。部署身份为
0.2.0 / `56fba282dbb93f588ea73c0d201e56d090630d15` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/
`1388a8612064bff1855eb53b2d250a67ee2e4d90e992f512a7a362a604b86e42`；client bundle
`2026-10-19.1` 已交付，Mac 需重钉 source/binary。回滚配方：`stop.ps1` → `bin` 与
`bin.backup-bdcada24` 互换 → `start.ps1`。

### 2026-10-19 部署记录：板块族单连接快照

2026-10-19 晚间修复并部署 `330159a`：TDX 板块三族（`BoardDirectory` / `BoardConstituents` /
`BoardMemberships` 的 Tdx 路由）此前按 30 KiB 分片逐片重开 TCP + 三次握手下载块文件，
分片级超时沿用 60 s 的 provider 超时，盘中实测目录 3.4–4.9 s 且出现 66 s 长尾，逐片
故障转移还可能把不同服务器的文件版本拼在一起而无校验。现改为单连接哈希稳定快照
（一条连接完成握手 + meta + 分片 + 复核，前后 size/hash 不一致整批拒绝），故障转移
提升到整文件粒度，分片级超时解耦为 5 s。合同与 `contract_sha256` 未变。

实测（收盘后 mTLS 直连，顺序多次）：目录 3.4–4.9 s → 0.88–1.11 s；成分（概念文件）
4.8–5.4 s → 1.48–1.60 s；显式 Tdx 反查 26.7–44.4 s → 2.4–2.9 s；新构建启动后 7.5 分钟
2064 次查询平均 112.5 ms（旧构建同期 237.8 ms）。证据：
`docs/evidence/2026-10-19-tdx-board-single-connection/`。部署身份为 0.2.0 /
`330159a7d83addcb82e602aa76792ddb8cdbbf03` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/
`eb1ea5a6c0c4cf3acb2199c49252d788251a776bc3ec71cae9d6f060b19929d8`；client bundle
`2026-10-19.2` 已交付（自 10-18 起 Mac 侧已放开钉住，bundle 作为记录交付）。切换期间
一次 keepalive 在停机窗口内先把旧构建拉起，stop/swap/start 原子重试后切换成功。
回滚配方：`stop.ps1` → `bin` 与 `bin.backup-1388a861` 互换 → `start.ps1`。

### 2026-10-19 部署记录：板块缓存、TDX 池隔离、per-op 观测

同日第二轮，部署 `1a2cfe1`（合同与 `contract_sha256` 不变）：

- 板块文件源哈希缓存：每次调用把缓存哈希带进那条下载连接，meta 一致即返回
  已解析快照，哈希变化/缓存缺失才全量下载。实测重复调用目录 0.88–1.11 s →
  0.18–0.20 s，成分 1.48–1.60 s → 0.25–0.29 s，ConceptHits 1.37–1.61 s →
  0.20–0.22 s；冷路径不变。meta 失败仍 fail-closed，证据时间戳语义不动。
- TDX 池隔离：板块三族与 `security_profiles` 用独立 4 许可池（`tdx_concurrency=4`
  出现在 `server_started` 日志），不再与快 HTTP provider 争共享 blocking 池；
  仍 fail-fast。`BoardMemberships` 默认 Eastmoney，留共享池。
- 每 op 计数侧信道：每 60 s 输出 `target=grpc_metrics event=query_metrics
  operation=… count=… average_ms=… max_ms=…`；`GetHealth` proto 不变。

切换事故（如实记录）：23:16 第一次切换的 exe 未设 `MAGIC_MARKET_SOURCE_REVISION`
编译，`GetHealth.source_revision` 为空；23:24 补该环境变量重编（`option_env!`
不会随环境变化自动重编，需 touch 源文件），23:25 因 pid 文件缺失 stop.ps1
成为空操作，改用 `taskkill /PID` 后完成目录互换，23:26 启动成功（PID 93840）。
备份 `bin.backup-eb1ea5a6`（上一版）与 `bin.backup-3a0d6120`（中间构建）。
证据：`docs/evidence/2026-10-19-tdx-cache-pool-metrics/summary.json`。

下一轮（已定）：`technical_bars` 换源。Baidu `finance.pae.baidu.com` 在 2026-10-19
实测 337 成功 / 998 失败（HTTP 403 时好时坏），属可用性问题，换东财/腾讯日线或
加 fallback provider。

### 2026-10-20 部署记录：失败查询 seam 记录（op 61 可诊断性）

2026-10-20 早盘 `CurrentAuctionObservations`（op 61）在 09:25–09:30 连续向 Mac 返回
`FailedPrecondition / provider_response_invalid`（trailer 正确），但服务端该时段除每分钟
11 行指标外没有任何失败记录；用同构造 mTLS 探针复现同一拒绝时 `provider_failure` 会正常
落盘。为让失败不依赖臂级记录，共享 `query()` seam 现在为每个被拒查询落一条
`event=query_failure`：reason/provider 取自调用方收到的同一 `magic-error-detail-bin`
trailer，不写失败消息或 Provider 原文，`InvalidArgument`（调用方自有错误）不记。
Provider 类失败因此保留两条记录（`provider_failure` + 新 seam），其余失败仍各一条。

部署 `1c090cb`（合同与 `contract_sha256` 不变）：12:12:18 `stop.ps1` → `bin` →
`bin.backup-8fcb1afd` → `bin.new` → `bin` → `start.ps1`，listener PID 57672。
身份 0.2.0 / `1c090cb4…` / `dde8897c…` / `3260f774…`；bundle `2026-10-20.1` 已交付
（取代 `2026-10-19.3`，public 仅版本串与身份块不同）。证据：
`docs/evidence/2026-10-20-query-failure-log/`。

同日竞价窗口诊断（修复未定）：op 61 live 阶段上游对全部 46 行都不给
`auction_volume_ratio`（竞价量比），Mac 侧 P-02 因此 `valid_rows=0`；09:25–09:30 的
`stage=final` 兜底又被服务端 `state contradicts the requested stage` 拒绝。已在本机
布置 09:15–09:31 上游原始响应抓取（`C:\Users\13687\mmd_auction_capture.py`，计划任务
`AuctionStageCapture`），用于确认上游切换到 final 的时刻。

### 2026-10-21 部署记录：BoardConstituents 东财 BK 成分股

2026-10-21 下午为 Mac 侧补齐「按东财板块代码取成分股」：`BoardConstituents`（op 28）
新增 Eastmoney 臂，输入 `BK####`（大小写不敏感，可带 `eastmoney:` 前缀），返回
`board_code=BK####` / `board_name=<板块名>` / `category=Unknown` 的记录，
`provider=Eastmoney`、`source_at=null`。合同零变化（op 号、request schema 与
`magic.market.board_membership` 记录 schema 均不变），`contract_sha256` 仍为
`dde8897c…`。默认 provider 用 `set_default_provider` 显式钉在 `Tdx`（`tdx:` 旧调用方
不受影响）；BK 调用必须带 `preferred_provider=Eastmoney`，漏传会得到指名错误。
`category` 不由服务端猜测（BK 码不带类别），需要类别的客户端用 `BoardFlows` 的 BK 集合映射。

部署 `d75f09d`（含特性提交 `77ca0bf` 与默认路由钉定）：`stop.ps1` → `bin` →
`bin.backup-8d3ad640` → 新二进制 → `start.ps1`，listener PID 48948。身份 0.2.0 /
`d75f09de9e407e68140346bb1c7de788c2e5b604` / `dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688` /
`0ee33203fa477a0bedf6cac91d807db3d97e4aaa34aee01067ee63c6a4459ce2`。线上验证：
`BoardConstituents(BK1512, preferred_provider=Eastmoney)` 返回 11 只成分股
（`complete=1`、`batch=eastmoney-web:board-constituents:…`）；
`BoardConstituents(tdx:industry:融资融券)` 不传 provider 仍路由 `Tdx`；
`BK9999` 返回 `InvalidArgument`。设计与准入证据：
`docs/integrations/2026-10-21-eastmoney-board-constituents-gate-a-design.md`、
`docs/integrations/eastmoney-board-constituents.md`、
`docs/evidence/2026-10-21-eastmoney-board-constituents/`。回滚配方：`stop.ps1` →
`bin` 与 `bin.backup-8d3ad640` 互换 → `start.ps1`。

### 2026-10-21 部署记录：TechnicalBars 换源 Tencent

`293f421`：`TechnicalBars` 从 Baidu `quotation_kline_ab` 切到 Tencent `fqkline`
（`HistoricalBars` 已在用的同一条已验证家族）。原因是 Baidu 在 2026-10-19 实测
1335 次调用 998 次失败（HTTP 403，时好时坏）。合同与 `contract_sha256` 不变。

- 数据面可见变化：`ma5`/`ma10`/`ma20` 恒为 `null`（Tencent 不提供均线，旧 Baidu
  臂偶尔带出源端均线）；`amount` 恒为 `null`（该家族不返回成交额）；`volume` 仍
  为手；`adjustment` 仍为 `Unadjusted`；`source_at` 是最新一根 K 线的交易日。
- 实测（21:2x +08:00，重复 3 次）：`technical_bars` 71–78 ms / 20 条 / complete；
  `historical_bars` 70–123 ms；`realtime_quotes` 64–72 ms。
- 首次调用遇到一次进程级 DNS 解析失败（`web.ifzq.gtimg.cn`，Windows 11001），
  重试即成功，属瞬时解析抖动。
- 切换：21:13 `stop.ps1` → `bin.backup-0ee33203` → 新二进制 → `start.ps1`，
  listener PID 18956。身份 0.2.0 / `293f42120a6cf0dea70e8f4ba05f7eff9e6ac536` /
  `dde8897c…` / `192525a3a246342ca0e7c28de91bc215e8b8a3769e2d9a649eeed13010b84e1d`。
- bundle `2026-10-21.1` 已交付；`build_client_bundle.ps1` 补入两份 Eastmoney 公共
  文档，并把 `grpc-external-api.md` 里指向内部 Gate A 设计的链接改为纯文字引用
  （公共文档不应链接不随 bundle 交付的内部设计）。

剩余待办（未排期）：F10（`security_profiles`）TTL 缓存、板块缓存命中路径的短 TTL、
news TTL——三项都需要先拍板“允许多旧”。

### 2026-10-22 部署记录：ErrorDetail.instruments（Gate B/D）

`c1e2629`：`ErrorDetail` 增加 `repeated string instruments = 12`，只在
`reason_code=no_last_traded_price` 时非空，内容是**最终失败臂**报出的缺价代码（请求序去重、
6 位、不带交易所后缀）；多臂不合并、不用首臂（BR-074）。三臂错误载荷改为
`magic_market_core::UntradedInstruments`，其 `Display` 即 wire reason 文本，因此
message 与字段由同一份列表生成、文案逐字节不变（`…: N instrument(s): a,b`）。
`ServiceError::ProviderFailure` / `ProviderRouteFailure` 各带 `instruments`；internal 兜底为空。
设计：`docs/integrations/2026-10-22-error-detail-instruments-gate-a-design.md`；文档：
`grpc-external-api.md` 的 ErrorDetail 段。
部署 `c1e2629`：`stop.ps1` → `bin` ↔ `bin.backup-b131ff58` → `start.ps1`，listener PID 41716。
身份 `0.2.0` / `c1e262953fd780fc81f317be2747f9dce0bdb5c7` /
`baca4ddb35c2be3456554fa9491e2cd52e319302a3bd6291f710766f22be5119`（**变了**）/
`e86c332dd3b699c43d61adeeb96f8928874b91ae23a10e2d2c1b278a350f4eda`。
`contract_sha256` 变化意味着必须重建 client bundle 并在 Mac 侧更新 vendored `market.proto`。
Gate C 真实样本（停牌/竞价前）待 2026-10-23 09:15–09:25 窗口采集。

### 2026-10-22 部署记录：Tencent 日线除权行解码（HistoricalBars / TechnicalBars）

`f4e5e6e`：Tencent `fqkline` 的日线行在除权日会带第 7 个元素（分红对象
`{nd,fh_sh,djr,cqr,FHcontent}`，如 `10派2.49元`），解码器要求恰好 6 列，于是整只票
`FAILED_PRECONDITION: day bar row has 7 fields; expected 6`。现在仅当「6 列 + 第 7 个元素是
对象」时忽略该注解；非对象的第 7 字段仍报错，日内 8 列形状不变；价格/量六列语义与
`record` schema 不变（`contract_sha256` 未变）。
实测（同批 20 只、`limit=60`）：部署前 9 失败 / 11 成功 → 部署后 20/20，全部
`records=60 complete=1 provider=Tencent`。
附带 `f514634`（fix(test)）：补齐 router 分类器对 `NoLastTradedPrice` 的覆盖（`63d488c` 新变体
导致工作区测试编译失败）。
部署 `f4e5e6e`：`stop.ps1` → `bin` ↔ `bin.backup-60b39a76`（旧二进制 `60b39a76…`）→ `start.ps1`，
listener PID 105444。身份 `0.2.0` /
`f4e5e6e7de3a8254c433588c18235844d15fc4d8` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/
`b131ff5866a7b1d3de30df5fa1139cd7e59b8cbf7d73f6b49ee3d27944a25c65`。
证据：`docs/evidence/2026-10-22-tencent-bar-dividend-row/`。未重建 client bundle：proto 未变、
`contract_sha256` 未变，且 Mac 侧身份钉住已于 2026-10-18 放开（四字段已随回执交付）。

### 2026-10-22 部署记录：缺价整批拒绝的分类修复（no_last_traded_price）

行情三臂（Sina/Tencent/Tdx）此前对「没有最新成交价」的票一律整批失败，且分类各不相同：
Sina → UNIMPLEMENTED、Tencent → FailedPrecondition（只报第一只）、Tdx → InvalidData。
现在三臂先扫全批、一次性收集全部缺价代码，统一返回
`reason_code=no_last_traded_price`、gRPC `FAILED_PRECONDITION`、`retryable=false`，
消息形如 `no last-traded price for one or more instruments: 2 instrument(s): 600396,603915`。
合同不变（quote schema 与 proto 都没动）。调用方据此剔除这些票重试或改用 OrderBooks。

部署 `63d488c`：`stop.ps1` → `bin` → `bin.backup-293f4212` → 新二进制 → `start.ps1`，
listener PID 105832。身份 0.2.0 / `63d488cbb28c719be4060d7766b77f92632608a2` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688` /
`60b39a76277dde157ff9976d39b5d397ac37d5ce2c83746a176064e7a2391ad2`。
线上验证（2026-10-22 09:10 竞价前）：`RealtimeQuotes(600519, Sina)` →
`FAILED_PRECONDITION` + `…1 instrument(s): 600519`；同票 `Tencent` 仍正常返回。

### 2026-11-04 部署记录：Hithink 竞价校验诊断

`5b45768`：为 `Auctions` / `CurrentAuctionObservations` 的 Hithink 校验失败增加服务端
诊断原因。只把仓库生成的 `auction_validation=...` 文本（阶段、`data_status`、
`auction_phase`、请求/实际行数、字段名）写入 `provider_reason`，去掉控制字符并限制
256 字符；其他 operation 仍为 `category=protocol`。对 Mac 暴露的错误码、message 和
proto 均未变化，Mac 仍只看到 `provider_response_invalid`；这不是 Hithink 原始报文留存。

部署：`stop.ps1` → `bin` ↔ `bin.backup-93930f46` → `start.ps1`，listener PID 46312，
tdx-agent PID 22396。身份 `0.2.0` / `5b457681be538304d35cd0625021e669e6458874` /
`baca4ddb35c2be3456554fa9491e2cd52e319302a3bd6291f710766f22be5119`（不变）/
`e1d3f0ee37e5f0b5543f4f14fb5c0c1dec969c9a6f32c7623d7ea2e9dd1d5e9e`。
`CurrentAuctionObservations` 600519 `final` 实测 `records=1 complete=1
selected_provider=HithinkFinance`；`RealtimeQuotes` 600519 实测成功。
回滚：`stop.ps1` → `bin` 与 `bin.backup-93930f46` 互换 → `start.ps1`。

2026-11-04 09:25 的原始 Hithink 响应在旧进程内未落盘，无法事后恢复；本次诊断只对
后续失败生效。2026-11-05 09:24:30–09:27:00 的原始报文抓取任务仍按计划运行。

### 2026-11-16 部署记录：SetWatchlist 终端自选股镜像

`4cdf874d097a998ce60302026c0653dd0ce44b68`：`SetWatchlist` 在设置
`MAGIC_TDX_WATCHLIST_HOME` 时，会在下发 Agent 命令前把同一列表原子写入
`<home>\T0002\blocknew\zxg.blk`；失败整单拒绝，revision 不前进；含 BJ 的列表拒绝；
不写 `zxgmore.dat`。默认未设置环境变量时行为不变。无 proto 变更。

部署：`stop.ps1` → `bin` ↔ `bin.backup-e1d3f0ee` → `start.ps1`；运行时
`start.ps1` 增加 `MAGIC_TDX_WATCHLIST_HOME=C:\new_dfcf_v6`（仓库副本同步）。
身份 `0.2.0` / `4cdf874d097a998ce60302026c0653dd0ce44b68` /
`3ee2cd2df741c1a19ce3dadf86f851a3b766016bf2f8f0ecf4d421afb00548f3` /
`24a90c464aa8b31356588326a1fa38b57a46306e985f6a611589c7edfb33eacd`。

联调：先用临时 `MAGIC_TDX_WATCHLIST_HOME` 指向 scratch TDX 目录，调用
`SetWatchlist` 传入当前 9 只监控标的（返回 `unchanged`），scratch `zxg.blk`
被替换为 9 条、原文件备份成功；随后恢复 `C:\new_dfcf_v6` 并重启，真实自选股未被启动流程改写。
`RealtimeQuotes` 600396 实测 `complete=1`、`selected_provider=Tencent`。

注意：镜像启用后，下一次 `SetWatchlist` 会用监控列表完整替换终端自选股（监控列表只接受
EQUITY，`1999999` 指数条目会被移除）；TDX 必须完全重启后才显示，Ctrl+R 无效。
未生成新 client bundle（contract_sha256 未变，Mac 身份钉住已放开）。
回滚：`stop.ps1` → `bin` 与 `bin.backup-e1d3f0ee` 互换 → `start.ps1`。

### 2026-11-23 部署记录：自选股镜像日志与端到端落盘

`8c8201a1ca59d3c3a2ca27e031e8b75f0b4c41ac`：`SetWatchlist` 镜像成功后写一条
`event=watchlist_mirrored`（request_id、目标路径、条数），用于区分“没调用”和“调用了但没写”。
无合同/proto 变更，`contract_sha256` 保持 `3ee2cd2d…`。

端到端：以当前监控 9 只调用 `SetWatchlist`（返回 `unchanged`），
`C:\new_dfcf_v6\T0002\blocknew\zxg.blk` 从 5 条被替换为 9 条并生成备份，
日志出现 `watchlist_mirrored ... instrument_count=9`；`RealtimeQuotes` 600396 实测
`complete=1`、`source_at=2026-11-23T11:45:42+08:00`。

身份：`0.2.0` / `8c8201a1ca59d3c3a2ca27e031e8b75f0b4c41ac` /
`3ee2cd2df741c1a19ce3dadf86f851a3b766016bf2f8f0ecf4d421afb00548f3` /
`3e527b3e803cc0c45e901c6c9179ea2d5f509cf0b5403015be10dda1ddf06d70`；监听 PID 15672；
备份 `bin.backup-24a90c46`。

注意：镜像仍是整表替换；本次已把终端自选股覆盖为监控 9 只，指数 `1999999` 移除。
TDX 需完全重启后才显示。回滚：`stop.ps1` → `bin` 与 `bin.backup-24a90c46` 互换 → `start.ps1`。
未重建 client bundle（proto 未变、Mac 身份钉住已放开），身份记录以本节为准。

### 2026-11-24 client bundle 交付：2026-11-24.1

`WINDOWS_EXTERNALV1_RELEASE_IDENTITY_8C8201A_20261124_V1.md` 已写入 Mac 共享
`client-bundle/`，包装为 `windows-grpc-production-8c8201a-20261124.1/public/`。
`bundle_version=2026-11-24.1`，`source_commit=a8293fab1e5fad4049e31978079a21ac8944f1df`，
`deployment_build_identity` 为 `0.2.0` / `8c8201a1ca59d3c3a2ca27e031e8b75f0b4c41ac` /
`3ee2cd2df741c1a19ce3dadf86f851a3b766016bf2f8f0ecf4d421afb00548f3` /
`3e527b3e803cc0c45e901c6c9179ea2d5f509cf0b5403015be10dda1ddf06d70`；RPC 数 67\u3002
在交付目录 `public/` 内 `sha256sum -c manifest.sha256` 17 项全部 OK\u3002
取代 `WINDOWS_EXTERNALV1_RELEASE_IDENTITY_C1E2629_20261022_V1.md`ﻛwire 差异为
`ProviderAttemptDetail.instruments=7`（additive）\u3002未重启服务\u3002

bundle 由 [`tools/docs/build_client_bundle.ps1`](tools/docs/build_client_bundle.ps1)生成，
默认版本为 `2026-10-01.3`，使用 LF 格式的 `manifest.sha256` 校验公开合同文件。
精确来源提交以 `bundle-metadata.json` 的 `source_commit` 为准；包含部署身份时，还需与
`GetHealth.build_identity` 核对。

### 2026-12-07 部署记录：InstitutionalHoldings（op 68）

`2fc1838480956c78f66e309baed087699ca7bd2a`：新增 op 68 `InstitutionalHoldings`，
A 股季度末前十大流通股东（社保 / 基本养老 / 养老金产品），rank 1..10，B 股排除，
记录携带 `holder_type_rule_version=holder-type-v1`。无既有 op 行为回退。

身份：`0.2.0` / `2fc1838480956c78f66e309baed087699ca7bd2a` /
`71ec8e2424a270131fac7fa567457ca8332becc57a42be1bbd81f855ba0b9924` /
`cffad86adb0a9d3c774c9f8546d0f47f0c7d38611029dd7ce20e045b8ff5ea12`；监听 PID 12568；
备份 `bin.backup-3e527b3e`。运行时 `--blocking-deadline-ms` 从 180000 提高到 900000
（首次全市场快照约 210 s；runtime 与 repo 两份 `start.ps1` 已同步）。

上线验证：`GetHealth` 四字段一致；live `InstitutionalHoldings` limit=500 返回
page1 500/false、page2 500/false、page3 74/true，1,074 distinct，
`holder_type_rule_version=holder-type-v1`，null ratio=0；`2026-12-31` 返回
`FAILED_PRECONDITION` 且日志 `stage=report_not_published`；limit=1001 返回
`INVALID_ARGUMENT`。

Client bundle `2026-12-07.1` 已交付到
`client-bundle/windows-grpc-production-2fc1838-20261207.1/public/`，RPC 数 68，
`sha256sum -c manifest.sha256` 18 项全部 OK；身份文档
`WINDOWS_EXTERNALV1_RELEASE_IDENTITY_2FC1838_20261207_V1.md`。Mac 现有
`127.0.0.1:50052 -> 10.211.55.3:50051` 转发即可访问 op 68，不需要 50071 映射。

回滚：`stop.ps1` → `bin` 与 `bin.backup-3e527b3e` 互换 → `start.ps1`。
20 期回填 hash 清单仍在单独批次执行，不改变本次身份。

同一日热修（2026-12-07 16:25 +08:00）：20 期回填发现 2021Q4 全市场 count 含
旧三板 `400xxx.NQ` / `420xxx.NQ` 1,962 行，sentinel 原公式 `full - B` 会误判。
改为 `full - B - NQ`，上线 `d1b18a3ac7d373fa6dbbafb8abbec6c336e3af4a`：
`0.2.0` / `d1b18a3ac7d373fa6dbbafb8abbec6c336e3af4a` /
`71ec8e2424a270131fac7fa567457ca8332becc57a42be1bbd81f855ba0b9924` /
`2944a8dd169f2b14d0ccfa618efd407798765b35c04effe5259b2cb12417b70a`；PID 20476；
备份 `bin.backup-cffad86a`。live 2021Q4 返回 810 行（500/false + 310/true），
2026Q3 回归 1,074 行（500/500/74）不变。bundle `2026-12-07.2` 已交付
`client-bundle/windows-grpc-production-d1b18a3-20261207.2/public/`，取代
`2026-12-07.1`；回滚先换 `bin.backup-cffad86a`（2fc1838），再换
`bin.backup-3e527b3e`（8c8201a）。

运行时 stderr 日志统一携带 UTC RFC3339 时间戳。`GetHealth` 还返回源码 revision、协议
descriptor 与当前二进制 SHA-256；`GetHealth` 和
`GetListenerStatus` 通过向后兼容的追加字段提供无高基数标签的聚合 query、并发、Agent、
subscriber 和 replay 指标；成功行情请求不逐条落日志，避免把同步日志 I/O 放入热路径。

## 明确边界

本项目只处理市场数据，不提供：

- 策略回测、参数优化、撮合、滑点、手续费、资金曲线或绩效归因；
- 模拟交易、实盘下单、撤单、账户、资金、持仓或成交回报；
- 数据库、数据湖、长期历史仓库或跨请求缓存；
- 客户端批次审计落库、去重/保留策略、FIFO/T+1 持仓账本或候选扫描解释；
- 对公共网页、厂商服务可用性和数据再分发权的 SLA 承诺；
- 未经证明的字段推导、跨源静默拼接或未授权接口访问。

当前没有完整 Level-2 集合竞价权限、CFETS DR007 机器接口授权和 IMF beta/SDMX
账户合同。完整 Level-2、DR007 和 IMF 合同继续保留为不可用；已有的 CFETS Shibor、
LPR 和官方汇率能力不受 DR007 授权缺口影响。窄版 `Auctions` 只返回同一妙想响应明确
提供的竞价成交量和成交额，匹配价、昨收、未匹配买卖队列、量比和 Provider 源时刻均
保持 `null`，不会从普通行情推导。同花顺扶摇另有正式
`CurrentAuctionObservations` 窄合同：调用方明确选择 `live` 或 `final`，记录保留源直接给出的
成交价、昨收、成交量（严格从手换算为股）、成交额、单一有符号未匹配量及其余竞价指标；
响应时间仅作为 `observed_at`。完整 `Auctions` 映射因快照本身未给交易日、逐条源时刻和
方向化未匹配队列，仍保持 repository-unadmitted，只能显式 `allow_unadmitted=true` 调用。
同花顺交易日历和竞价短线基准虽然包含日期，但日期不与该快照记录绑定，不能跨响应补证据。

A 股交易日历现由 `TradingCalendar` op 提供：SSE 2026 年 242 个交易日，口径为上交所
年度休市公告（上证公告〔2025〕45号）与国务院节假日安排的签入修订，逐段与公告核对并经
本地终端逐位交叉验证；它只能判定“该日交易所是否开市”，不含个股停牌，非 2026 年份与
SZSE 场所在 I/O 前 typed 拒绝。

`EconomicReleaseObservations` 只返回 Jin10 当前滚动公开窗口中真实存在的 type-1
结构化发布记录，并保留计划时间、发布观测时间、实际/预期/前值和逐条证据。普通新闻
`published_at` 不会被解析或复制成事件时间。完整 `EconomicCalendar` 因无法证明日期范围
完整性，仍保持 repository-unadmitted。

`EconomicReleaseSchedule` 使用 FRED 官方 `releases/dates`，按调用方给出的最多 366 天
日期范围返回已发布的 release ID、名称和日期。它是日期级日程观察，不包含也不伪造具体
发布时间、重要度、预期值或实际值；记录和批次 `source_at` 均为空。该窄合同已准入，完整
跨国家/机构 `EconomicCalendar` 状态不变。

`MarketBreadth` 的上市总数、涨跌平、涨跌停和覆盖率来自同一个妙想响应；这证明采集
原子性，但 Provider 没有给每个字段源时刻，因此 `maximum_source_skew_millis` 保持
`null`。gRPC `MarketRankings` 也只声明一次 Eastmoney HTTPS 响应中的 Top-N 快照，
不声明完整市场分页、截止位并列完整性或市场宽度。

TDX 历史 K 线、分时、逐笔、财务和公司行动可以作为外部回测系统的数据输入，但
“能够读取历史数据”不等于本仓库已经实现回测引擎。

TDX 本地终端集成只访问固定的 `http://127.0.0.1:17709/` 只读方法，不开放该端口，
不加载厂商 DLL，不依赖 Python，也不调用账户或交易接口。当前生产准入覆盖
`Now`、`Volume`、`Amount`、昨收、开高低和带完整 Core 证据的三类异动触发；源时间和
`source_record_count` 仍不可用，预热、冷却和 reset 不冒充异动触发。逐帧字段缺失只会
关闭对应字段的 admission；坏帧或 Monitor 输出关闭会以新 generation 重启，瞬时 gRPC
故障重连，而鉴权、配置和序列冲突仍明确失败。

诊断接口即使成功返回数据，也不会自动成为生产能力。只有完成合同测试、真实探针和
注册表更新的精确范围才能标记为 `ADMITTED`。

## 架构

```text
Provider crates
      │
      ▼
magic-market-core       标准化合同、证据和值对象
      │
      ▼
magic-market-router     质量门、来源时间门、顺序切源
      │
      ▼
magic-market-composition 绑定真实 Provider 与组合数据产品
      │
      ▼
magic-market-service    与传输无关的操作注册和准入门
      │
      ▼
magic-market-grpc-server 认证、限流、并发预算和外部 gRPC
```

TDX 本地监听是独立叶子链路：

```text
TdxW.exe
  └─ fixed loopback HTTP
       └─ magic-market-monitor-server
            └─ magic-market-tdx-agent（只向外连接）
                 └─ magic-market-grpc-server
```

核心 crate 不依赖 Protobuf、gRPC 或具体 Provider。Router 的生产依赖只有 Core；具体
数据源只在 composition 边界组合，避免公共合同反向依赖厂商实现。

主要 crate：

| Crate | 责任 |
| --- | --- |
| `magic-market-core` | Provider 无关的数据合同、证据、状态和值对象 |
| `magic-market-router` | 顺序切源、质量与新鲜度校验、attempt trace |
| `magic-market-composition` | 生产 Provider 和组合数据产品绑定 |
| `magic-market-service` | 操作注册、能力与 admission-before-I/O |
| `magic-market-grpc-contracts` | `magic.market.v1` Protobuf 合同 |
| `magic-market-grpc-server` | mTLS/Bearer 认证的只读 gRPC 服务 |
| `magic-tdx-rs` | 纯 Rust TDX 公共协议、历史数据和本地文件读取 |
| `magic-tdx-local-rs` | 固定 TQ-Local 客户端、监督状态机与协议合同 |
| `magic-market-monitor` | 无 I/O 的确定性异动规则与有界 replay |
| `magic-market-monitor-server` | Windows TDX 发现、轮询和监控进程 |
| `magic-market-tdx-agent` | TDX 主机到 gRPC 服务的出站 Agent |
| `magic-market-transport` | 固定 HTTPS allowlist、超时、body 上限和节流 |
| `magic-official-news-rs` | 八个官方机构的有界发布列表、同域原文与原生来源证据 |

其余 `magic-*-rs` crate 是各数据源的独立适配器。

## 快速开始

要求当前 stable Rust/Cargo，并安装 rustfmt 和 Clippy：

```bash
git clone https://github.com/Northofqing/magic-market-data-rs.git
cd magic-market-data-rs
cargo fetch --locked
cargo test --workspace --all-targets --locked --offline
```

构建主要服务：

```bash
cargo build -p magic-market-grpc-server --release --locked
```

运行真实数据探针示例：

```bash
cargo run -p magic-tdx-rs --example live_probe --release --locked
cargo run -p magic-tencent-rs --example live_probe --release --locked
cargo run -p magic-sina-rs --example live_probe --release --locked
cargo run -p magic-emquant-rs --example daily_bars_probe --release --locked --offline
cargo run -p magic-hithink-rs --example live_probe --release --locked
cargo run -p magic-official-news-rs --example live_probe --locked --offline -- nbs
```

真实探针会访问外部数据源，不属于离线测试。部分 Provider 需要运行时凭据或厂商授权；
凭据只能放在本地环境文件或进程环境中，不能提交到 Git。

gRPC 的 TLS、Bearer Token、启动参数、客户端证书和调用示例见
[部署手册](docs/DEPLOYMENT.md)与
[gRPC 外部对接文档](docs/integrations/grpc-external-api.md)。Protobuf 文件位于
[`market.proto`](crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto)。

官方发布采集器可先执行一轮，检查本地日志：

```bash
cargo run -p magic-market-composition --bin official-news-collector --locked --offline -- --output target/official-news.ndjson --interval-secs 300 --limit 5 --rounds 1
```

去掉 `--rounds 1` 后持续运行，每轮串行访问八源，在整轮结束后等待 300 秒；Ctrl+C
停止。每次列表或原文查询独立记录成功或失败，成功行包含完整证据，保留重复观察。
输出目录必须存在，同一日志只允许一个采集器写入；操作者负责文件轮换。
它直接调用 Rust 组合层，不依赖 gRPC 连接，也没有自动安装为系统服务。

Windows 工作站可将完整 gRPC/TDX runtime 配置为当前用户登录后自动启动：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/runtime/install-windows-autostart.ps1
```

安装脚本写入当前用户的标准 Windows `Run` 启动项，默认延迟 20 秒并幂等检查 PID，避免
重复进程。它有意使用当前用户的交互会话，不以 `SYSTEM` 身份运行，否则 TDX 同用户/同会话
验证以及用户级 Provider 凭据会失真。移除启动项使用
`tools/runtime/uninstall-windows-autostart.ps1`。
该启动项只启动 gRPC/TDX runtime；官方发布采集器仍需单独启动。

## 如何扩展

新增数据源或数据族按以下顺序进行：

1. 在 `magic-market-core` 复用或定义 Provider 无关的受检合同；缺失字段必须保持缺失。
2. 在独立 Provider crate 中实现固定端点、严格解析、单位转换、来源证据和有界请求。
3. 如涉及 HTTP，先完成 Gate A 设计并同步
   [`http-transports.tsv`](docs/integrations/http-transports.tsv)，不得绕过域名/路径 allowlist、
   超时、响应大小、重定向和限速策略。
4. 在 Router/Composition 中绑定质量门、切源顺序和真实 Provider，禁止下游路径依赖或
   Provider 身份伪造。
5. 在 Service 注册操作；需要外部访问时再追加 Protobuf 和 gRPC 映射。
6. 完成确定性合同测试、错误测试、有界真实 probe，并更新
   [`admissions.tsv`](docs/integrations/admissions.tsv)。

所有变更遵循 [工程规则](docs/ENGINEERING_RULES.md)和
[业务规则](docs/business_rules.md)中的 Gates A–D。未完成准入的实现只能作为显式诊断，
不能对外宣称生产可用。

## 稳定性

- 请求和分页默认原子化：任一页失败时不返回伪造的部分成功。
- 多字段快照只有在同一响应内完成身份、单位、日期和交叉字段校验后才成功；多次请求
  不会被静默拼成“原子快照”。
- 所有网络、队列、重放、响应体、分页和并发都有显式上限。
- Provider 使用固定域名/路径、超时、限速和响应校验；需要的端点由注册表机械检查。
- Provider 原始证券身份在对应适配器边界规范化；例如 CLS 的精确大写北交所
  `920403.BJ` 映射为规范北京市场身份，客户端不需要放宽或猜测代码格式。
- 数据错误使用类型化错误，不通过解析日志文本恢复业务语义。
- 缺失值不填零；当前本地时间只能写入 `observed_at`，不冒充 Provider `source_at`；
  诊断成功不提升生产准入。
- TDX 断连、终端重启、序列跳变、监控列表变化和慢消费者都会产生显式 reset 或失败。
- Core、Router 和普通 Provider 禁止 `unsafe`；唯一例外是不可发布的 Windows TDX
  只读进程发现模块，并由合规检查限定边界。
- 发布物绑定 Git SHA、工具链、目标平台和 SHA-256 清单。

项目不承诺第三方数据源永远可用。上游协议、权限或页面变化后，相关能力可能明确失败，
必须重新通过真实探针才能恢复准入。

## 性能

- TDX 提供同步、异步、直连和 Smart 客户端；连接池、分页和响应解压均有界。
- gRPC 将阻塞 Provider 放入受并发预算约束的 blocking worker，不阻塞 Tokio worker。
- TDX 本地监听使用有界队列；累计成交额慢路径与价格/成交量快路径隔离。
- 事件订阅和 replay 同时受事件数与字节数限制；慢消费者不会无限占用内存。
- Provider client 应长期复用，共享连接池和限速器；不要为每条记录创建新 client。
- Router 不做缓存或跨源聚合，避免隐藏延迟和来源污染；应用的缓存、存储和批量调度由
  调用方负责。可选的官方发布采集器只提供按轮追加的本地查询日志。

实际吞吐取决于 Provider 限速、网络、监控标的数量和请求类型。本仓库不发布脱离这些
条件的统一 QPS/SLA 数字；部署时应使用目标数据源的 load probe 选择并发、超时和容量。

## 验证与发布

```bash
cargo fmt --all -- --check
cargo test --workspace --all-targets --locked --offline
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo doc --workspace --no-deps --locked --offline
bash tools/compliance/check.sh
bash tools/docs/check_links.sh
```

完整发布门（POSIX）：

```bash
bash tools/release/preflight.sh
bash tools/release/package.sh
```

Windows 使用现有 Rust/MSVC 工具链和 PowerShell 7.3+，生成 Windows `.exe`；
无需 Bash 或 WSL。原生预检必须提供当前候选的真实覆盖率报告，整体 80%、关键路径
95% 的门槛不变：

```powershell
pwsh -NoProfile -NonInteractive -File tools/release/preflight.ps1 -CoverageJson C:\path\to\coverage.json
# 全部门禁通过并提交当前候选后，再打包；脚本拒绝脏工作树和已有输出目录。
pwsh -NoProfile -NonInteractive -File tools/release/package.ps1
```

原生预检保存各命令的原始输出、退出码和回执；隔离构建目录在失败后保留。POSIX
脚本仍用于对应平台，其 Bash 语法检查不由 Windows 原生预检冒充执行。

## 线上能力探测

`tools/probes/local_bridge_capability_probe.py` 只读探测 ExternalV1 / LocalBridgeV1
线上能力：不写入、不改服务端状态、不重启任何服务。每个 op 使用独立临时目录，
支持 `--repeat` 复跑、`--json` 留证、`--selftest` 自检：

```bash
# Windows 自带 curl 无 HTTP/2 时，回退到 vendored python-h2（PYTHONPATH 指向 pylibs）
python tools/probes/local_bridge_capability_probe.py   --addr https://10.211.55.3:50051   --token-file <runtime>/client-bundle/bearer-token.txt   --tls-ca <runtime>/tls/ca.pem --tls-cert <runtime>/tls/tdx-agent.pem   --tls-key <runtime>/tls/tdx-agent-key.pem   --table target/bridge-probe/upstream_table.json --max-time 30   --json target/bridge-probe/probe.json
```

探测表逐 op 给出 schema 名、schema 版本与 params JSON；服务端按合同报错驱动收敛
参数（缺字段、provider 路由、业务时间门等）。2026-10-14 对正式部署实测 18 op：
16 OK，其余为环境前置（TDX 本地终端未运行）或业务时间门（Top-N 15:35 收盘门），
均 fail-closed，非服务端缺陷。

服务端构建身份以 `GetHealth.build_identity` 四字段自报
（service_version / source_revision / contract_sha256 / binary_sha256）。
对端客户端钉死身份时，以发布交换文件（client-bundle 目录的
REQUEST/RESPONSE 文档对）确认当前部署身份；任何重建 + 部署都必须先把新四字段
交付对端冻结后再上线，避免"钉死—重建—再失效"。

## 进一步文档

- [部署手册](docs/DEPLOYMENT.md)
- [gRPC 外部对接](docs/integrations/grpc-external-api.md)
- [gRPC 组合数据产品](docs/integrations/grpc-derived-products.md)
- [TDX 能力矩阵](docs/TDX_CAPABILITIES.md)
- [TDX 本地终端监听](docs/integrations/tdx-local-terminal.md)
- [同花顺扶摇 Financial API](docs/integrations/hithink-fuyao.md)
- [国内官方发布原文：八源准入与精度](docs/integrations/official-domestic-publications.md)
- [官方发布服务部署与实测记录](docs/evidence/2026-10-01-official-publication-service-deployment.md)
- [期货交割 v2 合同与调用](docs/integrations/grpc-futures-delivery-v2.md)
- [Provider 准入注册表](docs/integrations/admissions.tsv)
- [未准入 Provider 路径与显式替代](docs/integrations/unadmitted-provider-routes.md)
- [HTTP 传输注册表](docs/integrations/http-transports.tsv)
- [异步调用阻塞 Provider 指南](docs/integrations/async-blocking.md)

## 许可证

项目代码使用仓库声明的许可证。第三方数据、网页、SDK 和厂商组件仍受各自条款约束；
本项目的代码许可证不授予数据抓取、展示或再分发权。

# Gate A 设计：盘中异动事件（路线 B，2026-10-18）

状态：**待批准**（D1–D8，按编号拍板后进入实现）
来单：`grpc_handoffs/2026-10-17-windows-data-gaps-and-intraday-alert-request.md` §四
结论先行：订阅通道可复用；**配置通道必须新增一个 RPC**；v1 只能交付
`price_breakout` / `change_pct` / `volume_delta` 三类，`volume_ratio`、`block_trade`、
`custom` 无源，显式 typed 拒绝。

## 1. 现状（代码与线上实测）

- monitor 已在算三类异动：价格、金额、成交量；窗口 60 s、冷却 60 s、轮询 2 s
  （`crates/magic-market-monitor-server/src/analysis.rs:267-433`）。
- 事件族已准入 8 个：`local_terminal_*` 五个 + `local_*_anomaly` 三个
  （`crates/magic-market-grpc-server/src/events.rs` 的 `admitted_event_families`）。
- `Subscribe` 支持 `EventFilter.event_kinds` 过滤；`SetWatchlist` 已有 revision 语义，
  容量由 agent 上报（当前 `maximum_watchlist_instruments=2`）。
- monitor 由 tdx-agent 用 `magic-market-monitor-server.args.json` 启动
  （`crates/magic-market-tdx-agent/src/monitor.rs:10`）；改观察池要改该文件并重启 runtime。
- 现有 anomaly 事件是 `rule/transition/input_evidence` 结构，不是 Mac §4.3 的扁平字段。

## 2. 方案

1. 复用 `MarketEventService.Subscribe`，新增事件族 `local_intraday_alert`（D1）。
2. 新增配置 RPC `SetIntradayAlerts`（D2），请求/响应按 Mac §4.3：
   `alerts[]`（code/exchange/alert_type/direction/threshold/expire_at）+ `replace_all`，
   响应 `accepted`/`rejected`。
3. monitor 每轮询（2 s）对观察池逐条评估；触发即发事件，受每条件冷却与 rearm 约束。
4. 数据源只用本地终端 `get_market_snapshot` / `get_pricevol`，不新增网络源、不新增 HTTP 依赖。
5. 事件字段：`code`、`exchange`、`alert_at`（RFC3339 带 +08:00 与日期）、`alert_type`、
   `direction`、`threshold`、`current_price`、`trigger_value`、`stage`、`source`、
   以及 `rule_version`、`window_ms`、`observed_at`。

## 3. 必须写死的语义

- `volume_ratio`：本地终端没有量比、没有历史均量，无法计算。v1 用
  `volume_delta`（窗口内累计成交量增量，单位股）替代；请求 `volume_ratio` → typed
  `Unsupported`。
- `block_trade`：本地终端没有逐笔/大宗成交；盘中实时拿不到。v1 typed `Unsupported`
  （历史大宗走 op `BlockTrades`，不是盘中推送）。
- `custom`：v1 不提供表达式引擎，typed `Unsupported`。
- `stage`：本地终端只有当前观测，没有集合竞价阶段；事件固定 `stage=live`，
  收盘后停止评估，**不伪造 `final`**。
- 阈值语义：`price_breakout` = 绝对价（配合 `direction=up/down`）；
  `change_pct` = 相对昨收的百分比（不是窗口涨跌幅）；`volume_delta` = 窗口增量股数。
- `alert_at` 取 monitor 触发时刻（带日期），不是行情源时间；`observed_at` 保留源观测时间。

## 4. 容量与失败语义

- 观察池上限从 2 提到 16（D7）；告警条件上限 64（每票每类型一条）。
- 非交易时段接受配置但不触发；`expire_at` 到期由 monitor 自动失效。
- 任一条件非法（代码/交易所/类型/阈值/过期时间）→ **整批拒绝**（D4 推荐），
  `accepted=0`、`rejected=n` 并逐条给 reason；不做部分接受。
- monitor/agent 不在线 → 配置返回 typed `Unavailable`，不假装接受。
- 配置是内存态：runtime 重启后清空，Mac 需重推（D6）；v1 不落盘。

## 5. 决策点（推荐值）

| 编号 | 决策 | 推荐 |
| --- | --- | --- |
| D1 | 事件族命名 | `local_intraday_alert`（与既有 `local_*` 一致；Mac 侧映射成 `tdx_intraday_alert`） |
| D2 | 配置通道 | 新 RPC `SetIntradayAlerts`（不扩 `SetWatchlist`，避免语义混杂） |
| D3 | v1 类型 | `price_breakout` / `change_pct` / `volume_delta`；其余 typed `Unsupported` |
| D4 | 批次失败 | 整批拒绝 + 逐条 reason（与 fail-closed 一致） |
| D5 | 去重/冷却 | 每条件 60 s 冷却 + 阈值回落 rearm；`replace_all` 幂等 |
| D6 | 持久化 | v1 内存态 + 重启重推；不落盘 |
| D7 | 容量 | watchlist 16 / alerts 64 |
| D8 | 合同节奏 | 先拍板 D1–D7 再改 proto；新增 RPC 会改 `contract_sha256`，但不占 `MarketDataService` 的 op 号 |

## 6. 不交付

- 路线 A（抓 TDX 客户端 GUI 预警）：不做——不可编程写入，且需 GUI 自动化。
- 秒级/逐笔/大单/量比：无源或不在 v1。
- 历史回放与归档：事件只进现有 replay buffer（1000 条 / 16 MiB），不承诺长期存储。
- 自定义脚本/表达式：不在 v1。

## 7. 验收（拍板后按此测）

1. `SetIntradayAlerts(replace_all=true, 6 条)` → `accepted=6`；随后用不同 6 条重推，
   旧条件不再触发。
2. 盘中触发 → 30 秒内收到 `local_intraday_alert`，字段齐全，`alert_at` 含日期与时区。
3. 非交易时段调用不报错、不触发；`expire_at` 到期后失效。
4. 非法条件整批拒绝，逐条 reason；monitor 离线时返回 `Unavailable`。

## 8. 需要拍板

D1–D8。最关键两项：**D3（v1 只三类，量比/大单明确不做）** 与
**D2（新增 RPC 会改合同摘要）**。拍板后我再改 proto、monitor 规则与测试，并出 bundle。

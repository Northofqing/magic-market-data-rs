# 集合竞价观测：阶段语义与消费口径

日期：2026-11-24
适用 op：`CurrentAuctionObservations`（op 61，`magic.market.current_auction_observations.request` v1，provider `HithinkFinance`）
性质：消费端口径文档；无合同变更、无代码变更。

## 1. 结论

同一个 op 在不同时间返回的字段可用性不同，原因是源端竞价阶段，不是接口缺字段。
09:15–09:20 只有指示价和未匹配量；09:20 之后才有累计成交量/额；09:25:28 之后才有量比和昨日量比。
消费端必须按阶段读取，不能把 null/0 当成“没有竞价数据”。

## 2. 实测时间线

2026-11-05 样本（`target/evidence-20261105-auction/mmd-auction-20261105.jsonl`）：

| 时间 | 源端 phase | data_status | price | volume | amount | volume_ratio |
| --- | --- | --- | --- | --- | --- | --- |
| 09:15–09:20 | order_entry | live | 有 | null / 0 | 0 | null |
| 09:20–09:24 | no_cancel | live | 有 | 有 | 有 | null |
| 09:25:00–09:25:20 | matched | final | 有 | 继续跳变 | 有 | null |
| 09:25:28 之后 | matched | final | 有 | 最终值 | 有 | 有 |

2026-11-24 09:15:51 实测 600519/000001：
`auction_phase=order_entry`、`data_status=live`、`auction_price` 与 `pre_close_price` 有值、
`auction_unmatched` 有值；`auction_volume_shares=null`、`auction_amount=0`、
`auction_yesterday_ratio_pct=null`、`source_at=null`。

2026-11-24 收盘后 final 实测 600519：
`auction_phase=closed`、`data_status=final`、`auction_volume_shares=76300`、
`auction_amount=108727500`、`auction_yesterday_ratio_pct=1.3392%`、`open_price=1425.0`。

## 3. 字段语义（按合同）

- `requested_stage` 是调用方请求的 live/final，不代表返回已经 final；以 `data_status` 和 `auction_phase` 为准。
- `auction_unmatched` 是有符号的源端原值，**源端没有定义单位和正负方向**；不要把它解释成“买一剩余”或“卖一剩余”。
- 合同没有交易日期、没有 provider 事件时间；`source_at` 当前为 null。不要用本地时间或文件名补 `source_at`。
- `auction_volume_ratio` 与 `auction_yesterday_ratio_pct` 只在匹配完成后有值；为 null 不等于 0。
- 停牌或源端不可用时 `data_status` 可能是 `suspended`；不要用空记录表示停牌。

## 4. 轮询建议（Mac 侧）

1. 09:15:00–09:20:00：只取 `stage=live`，只使用价格/涨跌幅/未匹配量；不要等到成交量再判断。
2. 09:20:00–09:25:00：继续 `stage=live`，此时成交量和成交额开始有值，可用于量能判断。
3. 09:25:00–09:25:40：轮询 `stage=final`，直到 `data_status=final` 且 `auction_volume_shares` 非空；
   09:25:28 之前请求 final 可能得到非 final/未就绪，视为“再等”，不要判为数据缺失。
4. 每个快照保存 `batch_id`、`observed_at`、`auction_phase`、`data_status`；历史只能由 Mac 轮询落库，Windows 不提供竞价历史。
5. 请求失败按 gRPC 状态处理；`FAILED_PRECONDITION` 先看是否是阶段/标的映射问题，不要无界重试。

## 5. 边界

- 全量 `Auctions` op 仍被 Hithink `source_fields` 阻断；当前只有 op61 快照。
- 09:15–09:20 的逐笔/逐档变化不提供；只有请求时快照。
- 09:25 的 `OrderBooks` 失败若是本地桥/腾讯路径，不要归因到 op61；Windows `OrderBooks` 实测正常。
- 北交所代码必须映射为 `.BJ`（920xxx）；映射成 `.SH` 会被源端静默丢行并触发整批 row_count 校验失败。

## 6. 证据

- 2026-11-05 抓取：`target/evidence-20261105-auction/mmd-auction-20261105.jsonl`
- 2026-11-05 根因：`target/evidence-20261105-auction/ROOT_CAUSE.md`
- 2026-11-24 09:15/10:10 直连 probe：`CurrentAuctionObservations`，provider `HithinkFinance`，`complete=1`

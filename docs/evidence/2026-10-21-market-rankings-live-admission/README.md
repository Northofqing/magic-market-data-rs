# MarketRankings / BoardFlows 生产可用性核实（2026-10-21）

## 被核对的说法（Mac 侧清单）

| 能力 | 结论（Mac 侧记录） | 归属 |
|---|---|---|
| gRPC `MarketRankings` | 不可用（provider 未返回可信 batch evidence） | Windows 侧 |
| 新浪降级 | 可用，但只有 `leader_name` | 数据源限制 |

## 实测结论（Windows 侧，2026-10-21 14:35–14:42 +08:00）

部署身份：`0.2.0` / `1c090cb4d3f5632d1c63497a51c722d61d0b1fd9` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688` /
`3260f7742e16cd2d149f06a296e143f3c7bb202bcdf59e05b41b6864e4c5daaa`
（`SystemService.GetHealth` 读回，与 2026-10-20 12:12 部署一致，服务未换版）。

1. **`MarketRankings`（op 49）现在是 adapter 级放行且可返回完整批次**，不是“provider
   未返回可信 batch evidence”：

   - `VolumeRatio`：`admission=1 selected_provider=Eastmoney complete=1 records=5`，
     每行带 `source_rank`、`value`、`unit=Multiple`、`source_at`、
     `reported_universe_size=5580`、`fetched_count=100`、`evidence.batch_id`
     （见 `market_rankings_volume_ratio.txt`）。
   - `MainNetInflow`：同样 `complete=1`（见 `market_rankings_main_net_inflow.txt`）。
   - `SystemService.GetCapabilities` 对 op 49 报告
     `repository_admission=ADMITTED`、`runtime_available=true`、`provider=Eastmoney`、
     `blocker` 空（见 `capabilities.json`、`get_capabilities.txt`；全服 132 个 op，
     118 个 admitted 且 runtime_available）。

2. **能力边界仍然存在，但不是整条 op 不可用**：`kind=Industry/Concept/Region/
   Popularity` 一律 `UNIMPLEMENTED`（grpc 12），消息
   `Eastmoney full-market ranking kind Industry is not source-proven`
   （见 `market_rankings_industry_rejected.txt`）。即：个股榜单可用，板块榜单不从这个 op 出。

3. **板块榜单的正确入口是 `BoardFlows`（op 36），实测可用**：
   `admission=1 complete=1 records=3`，`category=Industry interval=Day1`，
   记录含 `board_code`（BK1201）、`board_name`、`rank`、`return_ratio`、
   `main_net`、`super_large_net/large_net/medium_net/small_net`、
   `leader_instrument`、`leader_name`、`evidence.batch_id`
   （见 `board_flows_industry.txt`）。已知字段缺口：`leader_return_ratio` 目前为 `null`。

## 对 Mac 侧的直接含义

- Mac 的 `BR-190` 把 `provider_capability_not_live_admitted` 固定pin在
  `magic-market-data-rs` revision `660902ff…` 上；该前提对本部署已过期。
  判定应改为运行时读 `SystemService.GetCapabilities`（逐 op 的
  `repository_admission` / `runtime_available` / `blocker`），不要把某次 revision 的
  结论写死成业务规则。
- 板块榜单不必用新浪降级：`BoardFlows` 已给 code / name / rank / 涨跌幅 / 主力净额 /
  领涨股名与代码，且带 batch evidence。新浪降级只保留作双源对照。
- `MarketRankings` 只应用于 `VolumeRatio` / `MainNetInflow`（个股），不要再向它请求
  板块类别；这正是 2026-10-18 已回复过的口径。

## 复现

```bash
cd C:/DevelopFile/magic-market-data-rs
py -3.13 <skills>/release-identity-handoff/scripts/query_op_probe.py \
  MarketRankings magic.market.market_rankings.request \
  '{"kind":"VolumeRatio","limit":5}' Eastmoney
py -3.13 <skills>/release-identity-handoff/scripts/query_op_probe.py \
  BoardFlows magic.market.board_flows.request \
  '{"category":"Industry","interval":"Day1","limit":3}'
py -3.13 <scratch>/caps_probe.py     # SystemService.GetCapabilities，打印 op 36/49
```

## 未覆盖

- 未验证 `Concept` / `Region` 在 `BoardFlows` 下的三个 interval 组合以外的分支。
- `leader_return_ratio` 为 `null`：未确认上游是否提供领涨股涨跌幅；若 Mac 消费该字段，
  需要单独定源（不属于 op 49 的范围）。
- 本文件是只读核实，不含任何合同/代码改动。

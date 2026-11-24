# TDX 公网 quote 断供与 T0Advice fallback 决策

状态：已决策（2026-11-02）；无 gRPC 合同变更，无生产代码变更  
范围：`RealtimeQuotes`、`OrderBooks`、`T0Evidence`/T0Advice 的本次故障处置

## 1. 结论

1. 本次故障在 TDX 公网行情链路，不在 T0Advice 算法。
2. Windows 端不新增本地 TQ Provider，不做双源并发竞速，不改 gRPC 合同。
3. `RealtimeQuotes` / `OrderBooks` 使用现有非 TDX fallback；当前实测为 Tencent，`complete=1`。
4. `T0Evidence` / T0Advice 继续不可用。`T0Evidence` 需要 quote、order book、daily bars、5 分钟 bars 四项完整证据；本地 TQ 目前只有 quote 和最佳一档买卖快照，不能补齐五档盘口；禁止用混源或降级数据伪造恢复。
5. Mac 侧若把这两个 op 钉死到 `Tdx`，需要改为默认路由或 `Tencent`；这是 Mac 消费侧动作，不是 Windows 合同变化。

## 2. 实测证据（2026-11-02，Asia/Shanghai）

### 2.1 TDX 公网失败

指定 `preferred_provider=Tdx`：

- `RealtimeQuotes`：gRPC 14，`[E2005] retry exhausted: max retry reached`
- `OrderBooks`：gRPC 14，`[E2005] retry exhausted: max retry reached`

服务日志：

- 13:11:01 起出现 `empty quotes, triggering health check`
- 健康检查：`parse error: [E2103] response length mismatch: security bar row 0 is truncated`
- 13:16:05/07：`no alternative server available`，随后 `provider_unavailable`
- `T0Evidence` 同时报 `provider_unavailable`

`E2005` 是最终包装；直接原因是 TDX 公网返回空 quote，健康检查又拿到截断的 security bar 响应。TDX 客户端对 E2103 类故障有 30 分钟服务器黑名单（`crates/magic-tdx-rs/src/net/client.rs:29-32`），因此重试可能被延迟到 TTL 之后，不代表上游已恢复。

### 2.2 本地 TQ 正常

`POST http://127.0.0.1:17709/`：

- `get_pricevol`：成功，`600396.SH` 返回 `Now=9.10`、`Volume=273787`
- `get_market_snapshot`：成功，返回 `Amount=24434.72`、`Open=8.95`、`Max=9.10`、`Min=8.70` 等字段
- `get_more_info`：成功，`HqDate=20261102`、`TPFlag=0`
- `TdxW.exe` 有两条 `7709` 连接，17709 正在监听

这证明“Windows 两侧都没有 quote”不准确：本地 TdxW 的 TQ 路径有 quote；失败的是服务端使用的 TDX 公网 provider，以及 Mac 本机独立 TDX 栈的对应路径。

### 2.3 非 TDX 默认路由正常

不指定 provider：

- `RealtimeQuotes`：成功，`selected_provider=Tencent`，`complete=1`，返回 600396 的完整体
- `OrderBooks`：成功，`selected_provider=Tencent`，`complete=1`，返回五档买卖盘

因此普通 quote/book 不需要新增数据链路；只需要 Mac 不把请求钉到 Tdx。

### 2.4 本地分钟线实测（2026-11-02）

`get_market_data` 接口本身支持 `1m`、`5m`、`15m`、`30m`、`1h`、`1d` 等周期，但当前客户端没有下载分钟数据：

- `period=1d`：600396 返回 3 条日线，日期为 20261029/20261030/20261102
- `period=1m`：600396、000001 均返回 `ErrorId=0`、`KlineTotal=1`，但 `Value=[]`
- `period=5m`：同样为空
- 客户端数据目录：`vipdoc/sh/lday` 有 4,850 个文件，`vipdoc/sz/lday` 有 4,377 个；`minline`、`fzline` 均为 0 个文件

所以“能拿分钟线”只在接口合同层成立；当前本机没有分钟数据。必须在 TDX 客户端下载分钟数据包后再验证，不能把空数组当行情。即使补齐，分钟 K 线是历史/已收盘数据，不是实时 quote 或五档，仍不能单独恢复 T0Evidence。

### 2.5 L1 五档边界

`get_market_snapshot` 的原始响应包含 `Buyp/Buyv/Sellp/Sellv` 五个数组，但当前客户端只在第 0 位填值，后四档为 `0.00/0`。2026-11-02 盘中实测 600396、600519、000001 均相同。

因此本地 TQ 能提供的是最佳一档买卖价量，不是完整五档 L1；Tencent 的 `OrderBooks` 才能返回完整五档，TDX 公网当前仍为空。

### 2.6 Tencent 短期重复采样

2026-11-02 交易时段，使用两只股票（600396、000001），每轮两只、10 轮：

- 指定 `preferred_provider=Tencent` 的 `RealtimeQuotes`：20/20 `status=0`，`complete=true`
- 指定 `preferred_provider=Tencent` 的 `OrderBooks`：20/20 `status=0`，`complete=true`
- 未指定 provider 的 `RealtimeQuotes`：20/20 成功，但 18 次由 Sina 返回、2 次由 Tencent 返回
- 未指定 provider 的 `OrderBooks`：20/20 由 Tencent 返回

这证明当前短窗口内路由可用，不证明长期 SLA。Tencent 仍可能受网页接口限流、字段变化或网络策略影响；需要跨时段重复采样才能给出稳定率。

## 3. 为什么不接本地 TQ

按当前约束，接入本地 TQ 会增加生产代码、Provider 语义、证据校验和 Mac 配置面，但没有解决本次 T0 缺口：

- 本地 TQ 没有 source timestamp、source record count；现有 quote/book 只能作为本地观察时间。
- 本地 TQ 当前只有快照和观察池范围，不是全市场。
- `T0Evidence` 还需要 daily bars 和 5 分钟 bars；本地 `get_market_data` 路径未准入，历史上出现过空值。
- 把本地 TQ 标成 `Tdx` 会混淆来源；标成 `LocalTerminal` 则需要 Mac 接受新 Provider，仍是消费侧合同行为变化。
- 双源并发会占用阻塞池许可，失败方不能及时取消；当前没有实测收益，不满足“先证明概率和收益”的前提。

如果将来要接，必须在现有函数内做最小映射，入口校验一次，内部靠类型流转；不新增通用 Provider/竞速框架，不增加重复校验。

## 4. 对 Mac 侧的最小动作

1. `RealtimeQuotes` / `OrderBooks` 不要设置 `preferred_provider=Tdx`；使用默认路由，或显式 `Tencent`。
2. 读取并记录 `selected_provider`、`complete`、`source_at`；不能把 Tencent 的结果当作 TDX 证据。
3. `T0Advice` 在 `T0Evidence` 恢复前不出建议；不用本地 TQ quote 单独拼接 T0 结果。
4. 若 Mac 本机桥自己直连 TDX，需要在该桥内处理；Windows 服务端无法替代 Mac 本机桥的内部调用。
5. Mac 实际请求未在 Windows 本机复测；上述是服务端合同与实测回执，Mac 侧需按自己的路径确认。

## 5. 验证命令

在 Windows 仓库根目录、运行时凭据可用时：

```bash
PYTHONPATH=tools/probes py -3.13 scripts/query_op_probe.py RealtimeQuotes magic.market.realtime_quotes.request \
  '{"instruments":[{"exchange":"Shanghai","code":"600396","asset_class":"Equity"}]}' '' 1

PYTHONPATH=tools/probes py -3.13 scripts/query_op_probe.py OrderBooks magic.market.order_books.request \
  '{"instruments":[{"exchange":"Shanghai","code":"600396","asset_class":"Equity"}]}' '' 1
```

预期：`grpc_status=0`、`selected_provider=Tencent`、`complete=1`。

指定 `Tdx` 时预期为 typed `Unavailable`，在 TDX 公网恢复前不得把它当作本地 TQ 可替代的证明。

## 6. 残余风险

- Tencent 不是 TDX 的独立上游证明；它只证明当前 quote/book 可用，不证明 T0 四类证据等价。
- TDX 公网恢复时间未知；30 分钟黑名单可能让恢复看起来更晚。
- T0Advice 继续不可用是正确失败，不是待绕过的障碍。
- Mac 若仍钉 Tdx，普通 quote/book 也会继续失败。
- 未来若要改 T0Evidence 来源或引入本地 TQ，需新 Gate A，不能把本文当实施授权。

## 7. 明确不做

- 不新增 op、Provider、admission 行或 HTTP/TLS 依赖。
- 不做本地 TQ 与 TDX 的双源竞速。
- 不把本地 TQ 伪装成 `Tdx`。
- 不用缺少 daily/5 分钟的证据生成 T0Advice。
- 不为理论边界增加并发、重试或防御分支。

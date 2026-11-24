# Windows → Mac：Qualified Trading Facts Authority 交付规格（条件性草案）

状态：草案，未实现，未分配 op 编号；当前**没有可交付 payload**

对应 Gate A：

`docs/integrations/2026-11-03-qualified-trading-facts-authority-gate-a-design.md`

本规格只定义“如果 Gate A 批准来源准入并完成证据”后 Windows 应向 Mac 交付的记录语义。它不表示 Windows 已经拥有可满足这些字段的来源，也不表示本批会修改 proto、service、BR 或 admissions。

## 0. 当前事实

- 现有 op 67 `QualifiedTradingFacts` 是 `provider_observed` 观察值，不是 authority；
- 现有 TDX `SecurityMetadata` / 腾讯 `MarketStatistics` 不能提供停牌、退市覆盖和权威价格带版本；
- Windows 2026-10-15 回执已说明不能按 Mac 来单交付；
- Mac `publish_authority_batch` 生产取数接线尚未完成；
- 因此本规格当前只能作为合同草案，不能作为“已可调用”的 API 文档。

## 1. 载体

建议新增一个只读 op，名称暂记：

`QualifiedTradingFactsAuthority`

编号、proto 枚举、RPC 方法和最终名称均随 Gate A 拍板，不在此预占。不得复用 op 67 的记录语义，不得把 `provider_observed` 结果改标为 authority。

若 Gate A 选择文件交付而不是新 op，本文件的记录字段、覆盖语义和失败语义仍适用；文件也必须带版本、哈希和明确的 `source_at`，不能靠文件名日期代替。

## 2. 请求

建议 schema：

`magic.market.qualified_trading_facts.authority.request`，版本 `1`

示例：

```json
{
  "schema": "magic.market.qualified_trading_facts.authority.request",
  "schema_version": 1,
  "as_of": "2026-11-03",
  "instruments": [
    {"exchange": "Shanghai", "code": "600396", "asset_class": "Equity"},
    {"exchange": "Shenzhen", "code": "001216", "asset_class": "Equity"}
  ]
}
```

边界：

- `instruments`：1..=50 个，去重，只接受沪深京 A 股个股权益（`asset_class=Equity`）；
- `as_of`：一个 `YYYY-MM-DD` 日期；必须落在来源声明的覆盖区间内；
- 未知字段拒绝；
- 不提供“空请求返回全市场”的语义；
- 单次响应上限沿用服务端 payload 预算，实际值在 Gate B 实测后冻结。

## 3. 记录

每个 instrument 一条记录。记录 schema 必须与 Mac 适配器已冻结的 authority schema 一致：

`magic.market.qualified_trading_facts`，版本 `1`

示例：

```json
{
  "instrument": {"exchange": "Shanghai", "code": "600396", "asset_class": "Equity"},
  "lifecycle": {
    "listed_on": "2001-08-27",
    "delisted_on": null,
    "covered_through": "2026-12-31"
  },
  "price_regime": {
    "board": "Main",
    "is_st": false,
    "tick_micros": 10000,
    "lower_price_micros": 9900000,
    "upper_price_micros": 12100000,
    "effective_from": "2026-11-03",
    "effective_through": "2026-11-03",
    "version": "sse-cpxx0201-20261103"
  },
  "suspension": {
    "covered_from": "2026-11-03",
    "covered_through": "2026-11-03",
    "windows": []
  },
  "evidence": {
    "provider": "Sse",
    "source": "sseinfo-authority-static",
    "source_at": "2026-11-03T08:00:00+08:00",
    "observed_at": "2026-11-03T08:00:02+08:00",
    "batch_id": "sseinfo:20261103:authority:000001"
  },
  "contract_version": "qualified-trading-facts-authority-v1",
  "fresh_through": "2026-11-03"
}
```

以上是**形状示例，不是已经取得的真实样本**；日期、价格、`source_at` 和 `batch_id` 不能当成 Windows 已交付的数据。

### 3.1 字段约束

`instrument`
- `exchange`：`Shanghai` / `Shenzhen` / `Beijing`；
- `code`：6 位、非空；
- `asset_class`：本合同只接受 `Equity`。

`lifecycle`
- `listed_on`：必填；
- `delisted_on`：可为 null；只有来源证明在 `covered_through` 前没有退市事件时才能为 null；
- `covered_through`：必填，且 `>= as_of`；来源只覆盖到更早日期时不得拉宽。

`price_regime`
- `board`：`Main` / `Star` / `ChiNext` / `Beijing`；
- `is_st`：来源布尔值，不得由名称前缀推导；
- `tick_micros`：正整数；
- `lower_price_micros` / `upper_price_micros`：正数，且分别能被 `tick_micros` 整除；`lower <= upper`；
- `effective_from` / `effective_through`：覆盖 `as_of`，`from <= through`；
- `version`：非空、可追溯的来源版本（含来源与日期/批次语义）。

`suspension`
- `covered_from` / `covered_through`：覆盖 `as_of`，`from <= through`；
- `windows[]`：必须显式给出；空数组只表示“来源证明该覆盖区间无停牌”，不表示“没有停牌数据”；
- 每段 `halted_from <= halted_through`；按时间升序、互不重叠、完全落在覆盖区间内。

`evidence`
- `provider`：必须是 Mac `ProviderId` 枚举内的实际来源（例如 `Sse` / `Szse`），不得用 `Composition` 代替来源身份；
- `source`：稳定、可追溯的来源标识；
- `source_at`：RFC3339，非空；来自来源本身或来源交付回执，不得用本地下载时间、文件名日期或当天 00:00 代替；
- `observed_at`：RFC3339，非空；`source_at <= observed_at`；
- `batch_id`：非空；同一响应内一致。

`contract_version`
- 必须等于 `qualified-trading-facts-authority-v1`。

`fresh_through`
- 必填，`>= as_of`；只写来源实际证明的覆盖终点。

### 3.2 不可表达的状态

以下状态不得用默认值填充：

- 无涨跌停 / 无价格控制：如果来源给的是 sentinel 或没有可用的正数上下限，不能填 `0`、`null` 或“没有限制”的普通数值；整个请求应按 typed `Unsupported` 失败，等待合同补上表达方式；
- 退市日未知：不能默认 `delisted_on=null`；只有来源证明无退市事件时才允许 null；
- 停牌状态未知：不能返回空 `windows[]`；没有完整覆盖就整批失败；
- 来源没有 `source_at`：不能交付，不得伪造时间。

## 4. 批次与失败语义

- 一次响应是一个批次；所有记录的 `evidence.batch_id` 相同，`observed_at` 取同一次取数观测；
- 任一条记录字段缺失、越界、证据不一致、覆盖率不足、身份重复或来源 sentinel 无法表达 → **整批拒绝**，不是跳过坏记录；
- typed 错误至少区分：
  - `capability_unadmitted`：来源未准入/无授权；
  - `InvalidRequest`：instrument 数量、重复、身份、`as_of` 格式/覆盖外；
  - `FailedPrecondition`：来源缺字段、覆盖率不足、`source_at` 缺失、停牌证据不完整；
  - `Unsupported`：来源语义无法表达（如无涨跌停 sentinel）；
  - 传输/上游故障沿用现有错误映射，不返回部分成功；
- `complete=true` 只表示请求内每个标的都按本合同产出，不表示历史全量、全市场或“无停牌”的全称证明。

## 5. 验收

Windows 侧（Gate C）：

1. 对每个实际来源给出一条真实样本，保留原始文件/响应、SHA-256、`source_at`、`batch_id`；
2. 正例：至少一只上海、一只深圳标的，字段全部通过 Mac 解析；
3. 负例：缺 `source_at`、覆盖不足、停牌窗口重叠、价格带不被 tick 整除、空停牌窗口无覆盖证明、来源未准入，均必须整批拒绝；
4. 两次重复取数在没有源变化时除 `observed_at`/`batch_id` 外一致；
5. 记录真实 payload 字节数，确认不超过服务端预算。

Mac 侧：

1. `publish_authority_batch` 接受样本，`QualifiedTradingFactsGateway::acquire` 返回 `Available`；
2. 候选入池 `recorded>0`；
3. `AccountMode` 不再因 `trading_fact_contract_not_delivered` 保守失败（仅限已覆盖标的）；
4. 行情价带可用；
5. 负例不得部分发布。

## 6. 非目标

- 不做全市场首批；
- 不做历史回填，除非来源实际提供并证明覆盖；
- 不从 K 线、成交量、OHLC、名称前缀、代码规则推断停牌/ST/板块/退市；
- 不用腾讯/TDX 当前观察值补 authority；
- 不修改 op 67 的 provider-observed 合同；
- 不用空 `windows[]` 表示未知；
- 不用未授权来源或未登记的 HTTP/TLS 依赖；
- 不在本规格中承诺 op 编号、发布时间或来源一定可得。

## 7. 版本与协调

- 记录 schema 版本 `1`，contract version `qualified-trading-facts-authority-v1`；
- 新 op 会改变 `contract_sha256`，Gate D 必须重建/交付 client bundle，并按当前 Mac pin 策略协调；
- Mac 的 publisher 接线在真实样本和合同冻结后进行；Windows 不替 Mac 改代码；
- 当前状态：不实现、不部署、不产生 payload；Mac 保持 fail-closed。

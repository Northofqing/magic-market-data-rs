# InstitutionalHoldings（op 68）合同

状态：Gate B/C 已通过；Gate D 已于 2026-12-07 部署（`d1b18a3`，bundle `2026-12-07.2`；`.1` 已被 NQ 热修取代）。Mac 侧重钉/单数 schema 适配待完成。仅 A 股季度末前十大流通股东快照。

## RPC 与 schema

- `MarketDataService/InstitutionalHoldings(QueryRequest) returns (QueryResponse)`
- `OPERATION_INSTITUTIONAL_HOLDINGS = 68`
- 请求：`magic.market.institutional_holdings.request`，version 1
- 记录：`magic.market.institutional_holding`，version 1

## 请求

```json
{
  "report_date": "2026-09-30",
  "holder_types": ["social", "basic_pension", "pension_product"],
  "cursor": null,
  "limit": 500
}
```

- `report_date`：季度末 `YYYY-03-31/06-30/09-30/12-31`；其他日期 `invalid_report_date`。
- `holder_types`：非空、唯一，且只能是 `social` / `basic_pension` / `pension_product`。
- `cursor`：服务端 opaque；首屏为 null；损坏或跨报告期/持有人集合/快照时 `invalid_cursor`。
- `limit`：1..=1000，缺省 500。

## 记录

```json
{
  "report_date": "2026-09-30",
  "instrument": {"exchange": "Shenzhen", "code": "000700", "asset_class": "Equity"},
  "holder_name": "全国社保基金一零四组合",
  "holder_type": "social",
  "holder_type_rule_version": "holder-type-v1",
  "rank": 2,
  "shares": 15550500.0,
  "free_float_ratio": 0.01693925852043,
  "update_date": "2026-10-30",
  "revision": "2026-10-31:15550500:9f2c0a1b2c3d",
  "next_cursor": null,
  "complete": true,
  "source_url": "https://datacenter-web.eastmoney.com/api/data/v1/get?...",
  "raw_sha256": "9f2c...64位小写hex",
  "evidence": {
    "provider": "Eastmoney",
    "source_at": "2026-10-31T00:00:00+08:00",
    "observed_at": "2026-12-07T04:16:04Z",
    "batch_id": "Eastmoney:institutional-holdings:2026-09-30:2026-12-07T12:16:04+08:00"
  }
}
```

- `rank` 1..10；`shares` 为股，正数。
- `update_date` = 公司 `NOTICE_DATE`；`source_at` = 来源 `UPDATE_DATE` 的 `00:00:00+08:00`。
- `revision` = `UPDATE_DATE:shares:raw_sha256 前 12 位`；同一主键的新值不覆盖旧值。
- `free_float_ratio` 为来源百分数除以 100；来源缺省时 null。
- `next_cursor` / `complete` 是页级字段，同一页每条相同；`complete` 与
  `QueryResponse.complete` 一致。

## 持有人分类

- `social`：`HOLDER_TYPE="全国社保基金"` 或名称含 `社保`。
- `basic_pension`：`HOLDER_TYPE="基本养老基金"`。
- `pension_product`：名称含 `养老金产品`；来源类型可能是 `其它`、`其他理财产品`、
  `企业年金`。
- `holder_name` 保留原文，不合并同名账户。
- 记录携带 `holder_type_rule_version`（当前 `holder-type-v1`）；分类规则变更必须升版本，
  不得静默改分类。

## 分页与完整性

- 服务端按 `(instrument code, rank, holder_name)` 排序，从快照缓存切页。
- `complete=true` 只在最后一页；`next_cursor=null` 且 `complete=true` 才算完整。
- cursor 绑定 `report_date + holder_types + batch_id`；快照变化时返回 `invalid_cursor`，
  调用方从第一页重取。
- 快照完整性：每个 100 代码区间单页 `count == rows <= 2500`，A 股区间行数之和等于
  全市场 count 减 B 股区间 count 再减旧三板 `400/420` count；任何短页、sentinel 不符或同键冲突整单失败。
- 快照缓存 1 小时；过期后重新取源。同一批次的 cursor 仍绑定原 batch_id，源发生修订时
  旧 cursor 返回 `invalid_cursor`，客户端从第一页重取。

## 错误

| reason_code | retryable | gRPC |
| --- | --- | --- |
| `invalid_report_date` | false | InvalidArgument |
| `unsupported_holder_type` | false | InvalidArgument |
| `invalid_cursor` | false | InvalidArgument |
| `report_not_published` | true | FailedPrecondition |
| `rate_limited` | true | Unavailable |
| `upstream_unavailable` | true | Unavailable |
| `source_schema_changed` | false | FailedPrecondition |
| `partial_page` | true | FailedPrecondition |

v1 的 gRPC 状态码沿用现有 Provider 错误映射；`report_not_published` 的文本前缀由
Provider 保证，客户端不得把空数组当未披露。

## 来源与证据

- 来源：东财 `RPT_F10_EH_FREEHOLDERS`，现有 allowlist 主机
  `datacenter-web.eastmoney.com`，路径 `/api/data/v1/get`。
- 每页原始响应字节保留，`raw_sha256` 按原始字节计算；`source_url` 保留完整请求 URL。
- 准入台账：`INSTITUTIONAL_HOLDINGS_ADMITTED`，证据见
  `eastmoney-institutional-holdings.md`。

## 边界

- 不返回 B 股、rank 11..20、未分类持有人、其他资产类别。
- 不返回原始响应字节（只给 `raw_sha256` + `source_url` + 服务端留档）。
- 不做持有人名称合并、模糊匹配或“国家队”等实体推断。
- 不提供账户、现金、持仓、委托或成交数据。
- 只证明季度末披露快照；不证明披露日内的实时变化，也不重建逐日持仓。

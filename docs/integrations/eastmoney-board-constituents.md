# 东财板块成分股（BoardConstituents / Eastmoney，2026-10-21）

## 数据源

`https://push2.eastmoney.com/api/qt/clist/get?pn=<页>&pz=<<=100>&po=1&np=1&fltt=2&invt=2`
`&fs=b:<BKcode>&fields=f12,f13,f14`

- `f12`：成分股代码（6 位）
- `f13`：市场（`1`=沪，`0`=深/北，与 `instrument_from_market` 的既有校验一致）
- `f14`：成分股名称（仅用于结构校验，不进记录）

板块名来自板块报价：
`https://push2.eastmoney.com/api/qt/stock/get?secid=90.<BKcode>&fields=f57,f58`
（`f57` 必须等于请求码，`f58` 为板块名）。

## 身份与边界

- 输入：`BK####`，大小写不敏感，可带 `eastmoney:` 前缀；`tdx:<category>:<name>`
  在本臂显式 `InvalidRequest`。
- 输出：`board_code=BK####`、`board_name=<f58>`、`category=Unknown`、
  `instrument=<f12/f13 校验后的 InstrumentId>`。
- `category` 不由本臂猜测：BK 码不携带类别，三套目录各 500+ 板块，
  单次有界调用无法证明；需要类别的客户端用 `BoardFlows(category)` 的 BK 集合映射。
- `source_at` 缺失：`clist` 的 `f124` 是逐股行情时间，不是批次原子时刻。
  记录只带 `ProviderId::Eastmoney`、本侧 `observed_at` 与
  `batch_id=eastmoney-web:board-constituents:<observed>`。
- `limit` 是源顺序前缀（与 TDX 臂 `.take(limit)` 同义），上限 4000。

## 完整性

- `pz=100` 分页，页间 `total` 必须恒定；收集到 `min(total, limit)`。
- 短读、跨页重复、`total` 漂移、`rc=0` 但 `data=null` → 整单失败，不给半批次。
- `rc=100/102` 且 `data=null` → `InvalidRequest`（码不存在）。

## 探针（2026-10-21，本地 Windows 直连）

| 命令 | 结果 |
|---|---|
| `board_constituents_probe BK1512 100` ×2 | `records=11 complete=true issues=[]`，1038 / 1041 ms |
| `board_constituents_probe BK0425 68` 串行 ×3 | `records=68 complete=true`，1211 / 1037 / 1036 ms |
| `board_constituents_probe BK0500 300` | `records=300 complete=true`，3051 ms（3 页） |
| `board_constituents_probe BK0500 5` | `records=5 complete=true`（前缀截断） |
| `board_constituents_probe BK9999 10` | `InvalidRequest("unknown Eastmoney board code BK9999 (rc=100)")` |
| `board_constituents_probe "tdx:industry:融资融券" 10` | `InvalidRequest(... BK#### ...)` |

样例（BK1512 生猪养殖，11 只）：`002714 300498 002157 600975 000735 603477 002124 001201 605296 000048 002100`。

## 准入

`BOARD_CONSTITUENTS_EASTMONEY_ADMITTED=true`；台账行见 `admissions.tsv`
（2 次独立 live + 3 次串行）。

## 调用方式

    QueryRequest {
      preferred_provider: "Eastmoney",
      payload: { schema: "magic.market.board_constituents.request", schema_version: 1,
                 data: {"board_code":"BK1512","limit":100} }
    }

不传 `preferred_provider` 时仍走 TDX 臂（默认 provider 未改）。

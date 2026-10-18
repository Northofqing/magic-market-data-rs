# 东财个股板块归属（BoardMemberships，2026-10-18）

## 数据源

`https://push2.eastmoney.com/api/qt/stock/get?secid=<1|0>.<code>&fields=f57,f58,f127,f128,f129`

- `f127`：行业板块名（如 白酒Ⅱ、汽车零部件）
- `f129`：概念板块名，逗号分隔（如 酿酒概念,西部大开发,电商概念）
- `f128`：地域板块名（如 贵州板块、山东板块）

## 身份与边界

- 身份：`eastmoney:industry:<name>` / `eastmoney:concept:<name>` / `eastmoney:region:<name>`；
  与 TDX 的名称型身份同构，不引入 BK 码。
- 请求：1..=50 只沪深 A 股；北交所 secid 路由未验证，显式 `Unsupported`。
- 占位 `-` 或空值不是板块；一只票没有任何板块则整单失败。
- 个股页没有单一原子源时刻，`source_at` 保持缺失，只记录本侧 `observed_at`。
- 与 `BoardFlows` 的 join 用同一来源的精确 `board_name`，不做模糊匹配。

## 探针（2026-10-18）

命令：`cargo run -p magic-eastmoney-rs --example board_membership_probe -- 1` 两次；
`... -- 3` 一次（串行）。

结果：每次 `records=31 complete=true issues=[]`，耗时 2026 / 2061 / 3001 / 3027 ms。
样例：

```
600519 industry 白酒Ⅱ
600519 concept  酿酒概念
600519 concept  西部大开发
000338 industry 汽车零部件
000338 region   山东板块
600396 industry 电力
600396 region   辽宁板块
```

## 准入

`BOARD_MEMBERSHIPS_EASTMONEY_ADMITTED=true`；台账行见 `admissions.tsv`（2 次独立 live + 3 次串行）。

## 部署验证（2026-10-18）

- 部署 revision `e2319f56357e8ce86e9eed9be2acf234dc5f9461`，GetHealth 四字段：
  `0.2.0` / `e2319f56…` / `dde8897c…`（不变）/ `bdcada24b8d266ca62bab154ea27231e932f943c82f4351f3be6d1ccf2c29769`。
- 线上探针（mTLS，`preferred_provider=Eastmoney`，600519/000338/600396）：返回
  `eastmoney:industry:白酒Ⅱ`、`eastmoney:concept:燃料电池概念`、`eastmoney:region:山东板块` 等记录，
  `provider=Eastmoney`、`source_at=null`、`batch_id=eastmoney-web:board-memberships:…`。
- 回滚目录：`bin.backup-0fa12108`。

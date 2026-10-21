# 东财板块成分股（BoardConstituents / Eastmoney 臂）Gate A 设计（2026-10-21）

## 背景

Mac 侧需要「按东财板块代码取成分股」：输入 `BK1512`，返回成分股代码列表，证据
provider 必须是 `Eastmoney`。现状：

- `BoardConstituents`（op 34）只有 TDX 臂，身份是 `tdx:<category>:<name>`，输入 BK 码会被拒。
- `BoardMemberships`（op 29）的 Eastmoney 臂是**反向**（票 → 板块名），不能替代。
- 2026-10-18 的东财板块归属设计（
  `docs/integrations/2026-10-18-eastmoney-board-memberships-gate-a-design.md` D1）
  当时只做票→板块；本次按用户 2026-10-21 的明确要求反转该选择。

**合同不变**：op 号、`magic.market.board_constituents.request`、
`magic.market.board_membership` 记录 schema 都不改；只新增一个 provider 臂。

## 决策

- **D1 形态**：在既有 `BoardConstituents` 上新增 Eastmoney 臂
  （`crates/magic-eastmoney-rs/src/board_constituents.rs`），不新增 op，不改 proto。
- **D2 输入身份**：`BK####`（大小写不敏感，允许 `eastmoney:` 前缀，统一规整为大写）。
  `tdx:` 前缀与其它形状在本臂是显式 `InvalidRequest`，不做静默空返回。
- **D3 输出身份**：`board_code = BK####`（与 TDX 的 `tdx:` 身份天然不冲突）、
  `board_name = 板块报价 f58`（先与 `f57` 校验一致）、
  `category = Unknown`、`instrument` 只取 `f12/f13` 且经 `instrument_from_market`
  校验交易所形状。
- **D4 category 缺口**：BK 码本身不携带「行业/概念/地域」，单次有界调用无法证明类别
  （三个目录各自 500+ 板块、分页 100，逐个比对会变成十几次请求）。因此不猜类别，
  记录 `Unknown`；需要类别的客户端用 `BoardFlows(category)` 返回的 BK 集合做映射。
- **D5 分页与完整性**：`pz=100`，页间 `total` 必须恒定；收集到
  `min(total, limit)` 为止；短读、跨页重复、total 漂移一律整单失败。
  `limit` 是「源顺序前缀」，不是「整块板」，与 TDX 臂的 `.take(limit)` 同义。
- **D6 上限**：`limit <= 4000`；最大真实板块（融资融券 BK0596，3886 只）在界内。
- **D7 路由**：`preferred_provider=Eastmoney` 显式选择。默认 provider 用
  `set_default_provider(BoardConstituents, "Tdx")` **显式钉住**，不依赖注册顺序，
  既有 `tdx:` 调用方不受影响；漏传 provider 的 BK 请求会得到指名的
  `InvalidArgument`，而不是被静默路由。服务端把「显式 Eastmoney 的 BoardConstituents」
  从 TDX 专用池移到共享 blocking 池（它是一次快速 HTTP 读取，不是 block 文件读取）。
- **D8 来源时刻**：`clist` 每行 `f124` 是各自个股的行情时间，不是批次原子时刻，
  记录只带 provider + observed_at + batch_id，`source_at` 缺失（与 Eastmoney
  `BoardMemberships` 同口径）。

## 错误映射

| 情况 | 归类 | gRPC |
|---|---|---|
| 非 BK 形状 / `tdx:` 前缀 | `InvalidRequest` | InvalidArgument |
| 报价或列表 `rc=100/102` 且 `data=null`（码不存在） | `InvalidRequest` | InvalidArgument |
| `data=null` 但 `rc=0`、`total` 缺失、短读、重复、total 漂移 | `Protocol` | FailedPrecondition |
| 传输/超时 | `Transport` | Unavailable |

## 未覆盖 / 风险

- 板块成分名单的变更时点（盘前、停牌、调样）未验证；本次只证明「读取当下名单」。
- BK 码与 TDX 名称型身份不可互转；跨源对齐只能经 `board_name` 精确匹配。
- `category=Unknown` 对按类别分组的客户端不友好，已在 D4 给出替代路径。

## 证据与准入

- 本地/生产探针：`docs/evidence/2026-10-21-eastmoney-board-constituents/`
- 准入台账：`BOARD_CONSTITUENTS_EASTMONEY_ADMITTED=true`，
  `docs/integrations/admissions.tsv` 新增一行。
- 合同 `contract_sha256` 不变；本次只动二进制。

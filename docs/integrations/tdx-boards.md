# TDX 板块族（目录 / 精确成分 / 反向成分）准入与证据

本文件是 `magic-tdx-rs` 板块三族的 BR-009 准入记录，同时承载
`BOARD_DIRECTORY_ADMITTED` / `BOARD_CONSTITUENTS_ADMITTED` /
`BOARD_MEMBERSHIPS_ADMITTED` 三个常量（声明制，无运行时门；三条路由本就注册上线，
本次只补齐台账行——见 `2026-10-14-tdx-board-zs-gate-a-design.md` §6.4 拍板）。

## 1. 生产接线与身份

| operation | 注册点（`crates/magic-market-composition/src/grpc_production.rs`） | provider |
| --- | --- | --- |
| `BoardDirectory` | `register_tdx_boards_client`（`~2650`） | `Tdx` |
| `BoardConstituents` | 同上（`~2671`） | `Tdx` |
| `BoardMemberships` | 同上（`~2688`） | `Tdx` |

- 数据面：TDX 公开协议板块文件 `block_fg.dat`（行业）/ `block_gn.dat`（概念），
  经 `TdxBlockClient` 读取；`TdxBoardProvider` 规范化（`docs` 规则 BR-014）。
- 板块身份：`tdx:industry:<名称>` / `tdx:concept:<名称>`（BR-026 现行生产身份）。
- `source_at = None`：板块包本身不含时间戳，不臆造；batch id 形如
  `tdx-block-files:<family>:<observed-time>`（无文件哈希）。
- 名称边界：板块文件只有证券代码、没有证券名称；需要名称的消费方按 BR-014
  经 `magic_market_router::join_board_membership_names` 与独立元数据批次拼接。
- 未准入面：`block_zs.dat` 维持"非准入面"（Index 显式拒绝、Region 保持
  `Unsupported`，不冒充指数/地域板块）。`BlockService` 三文件实现保持现状
  （仅服务 `ConceptHits`），不迁移、不复活 router 链。
- 服务器选择（2026-10-15 晚修正）：不再钉死单台主机——与 hq 路径共用
  `PRIMARY_SERVERS` 顺序故障转移，仅连接级故障（建连/超时/握手/断开）切换
  下一台；协议与数据错误原样返回。触发：固定主机 `180.153.18.170` 当晚出现
  连接超时与空 F10 节，同时 `117.34.114.14` 直连探针正常（目录 269 / 成分
  400 / 反向 24）。
- 传输形态（2026-10-19）：板块三族改为单连接哈希稳定快照——一条连接完成
  meta、全部分片与下载后复核，前后大小/哈希不一致整批拒绝；故障转移提升到
  整文件这一层，不再逐片重连（旧路径每个 30 KiB 分片都重开 TCP + 三次握手，
  盘中实测目录 3.4–4.9 s 并出现 60 s 级长尾）。板块文件的分片级建连/读/写
  超时与 provider_timeout（60 s）解耦为 5 s。证据见
  `docs/evidence/2026-10-19-tdx-board-single-connection/`。
- 源哈希缓存（2026-10-19 晚，同一构建）：每次调用把缓存里的源哈希带进那条
  下载连接，第一条 meta 的哈希与之一致就直接返回已解析快照（目录 0.88–1.11 s
  → 约 0.2–0.3 s，仅一次 meta 往返），哈希变化或缓存缺失则在同一连接上继续
  全量下载，不额外建连；meta 校验失败按原样报错（fail-closed，不用旧数据兜底）。
  缓存只保存至多三个板块文件的解析记录（约 3 MB），不参与 `observed_at` /
  `batch_id` 证据生成——证据仍由每次请求现场组装。
- 并发隔离（2026-10-19 晚）：板块三族与 F10（`security_profiles`）改用独立
  许可池（`TDX_CONCURRENCY_LIMIT = 4`），不再与快 HTTP provider 争共享
  blocking 池（8）；仍是 `try_acquire` fail-fast，第 5 个并发板块请求返回
  `ResourceExhausted`（`tdx concurrency is exhausted`），不排队。
  `BoardMemberships` 默认走 Eastmoney，留在共享池。
- 延迟观测（2026-10-19 晚）：服务端每 60 s 在结构化日志输出
  `target=grpc_metrics event=query_metrics operation=<name> count=… average_ms=…
  max_ms=…`。`GetHealth` proto 与 `contract_sha256` 不变（per-op 计数不走合同）。

## 2. 有界实网证据（2026-10-15 批次）

证据目录 `docs/evidence/2026-10-15-upstream-live-probes-214528/`（含 `summary.json`、
逐次 stdout/stderr 与二进制 SHA-256）。样本板块 `人工智能`（category=concept）、
服务器 `117.34.114.14`：

| 路由 | 实测（live ×2） | 串行加载（并发 1，每轮 ≤3 请求） |
| --- | --- | --- |
| 目录 | `directory_records=269`，目标板块存在；`board_live_probe_status=passed` | 3 轮 × 3 请求全部成功 |
| 成分 | `constituent_records=400` | 3 轮 × 3 请求全部成功 |
| 反向成分 | `000016` → `reverse_records=24` | 3 轮 × 3 请求全部成功（每轮 3/3，约 48–50s） |

两次 live 运行与九次加载运行全部通过；台账行以"2 live + 3 serial（每路由）"
登记。这是一次有界复探批次，不构成持续健康监测。

## 3. 边界与规则引用

- BR-014：板块目录/成分只来自经验证的 `block_fg.dat` / `block_gn.dat` 记录；
  重复板块/成员对报错；反向成分不返回未请求的证券；缺名/多身份/覆盖不完整报错。
- BR-026：规则文本已按两文件生产实现对齐（2026-10-15，含 `tdx:industry:` /
  `tdx:concept:` 身份与北京前缀边界）。
- 本文件不授予任何数据权利、不执行探针、不改变任何运行时行为。

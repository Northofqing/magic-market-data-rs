# 2026-11-16 TDX 自选股镜像（SetWatchlist）Gate C 证据

范围：D1b——复用 `MarketEventService.SetWatchlist`，在可选配置
`MAGIC_TDX_WATCHLIST_HOME` 下把同一列表镜像到终端 `zxg.blk`。
未部署；真实 SetWatchlist + Agent 联调待 Gate D。

## 1. 实现

- `crates/magic-market-grpc-server/src/events.rs`
  - `EventHub.terminal_watchlist_block: Option<PathBuf>` + `with_terminal_watchlist`。
  - `mirror_terminal_watchlist`：EQUITY:SH→`1<code>`、EQUITY:SZ→`0<code>`；
    BJ 与其他交易所拒绝；严格 ASCII、逐行 `[0-9]\d{6}` 校验；内容相同不写；
    备份到 `blocknew/watchlist-backups/zxg-<毫秒>.blk`；同目录临时文件 + `fsync` +
    `rename`；不写 `zxgmore.dat`。
  - `set_watchlist` 在 Agent 命令之前调用镜像；失败整单拒绝，revision 不前进。
- `crates/magic-market-grpc-server/src/main.rs`：启动时读取
  `MAGIC_TDX_WATCHLIST_HOME`；路径不含 `T0002/blocknew/zxg.blk` 时启动失败。
- `docs/business_rules.md`：新增 BR-075。
- `docs/integrations/grpc-external-api.md`：SetWatchlist 镜像语义与重启要求。

无 proto 变更，`contract_sha256` 不变；`binary_sha256` 随构建变化。

## 2. 测试（2026-11-16）

命令：`cargo test -p magic-market-grpc-server terminal_watchlist --locked --offline`

- `terminal_watchlist_mirror_writes_and_is_idempotent`：写入后文件为
  `1600519\r\n0000001\r\n`；第二次同内容调用不再产生备份（备份数保持 1）。
- `terminal_watchlist_mirror_rejects_unrepresentable_or_unknown_input`：BJ 拒绝
  （`FAILED_PRECONDITION`），文件不变；已存在 `ABC` 行拒绝，文件不变。

命令：`cargo test -p magic-market-grpc-server set_watchlist_mirrors --locked --offline`

- `set_watchlist_mirrors_the_terminal_block_file`：连接脚本化 Agent 后调用
  `set_watchlist`，响应 `state=restarting`，临时目录中的 `zxg.blk` 被替换为
  `1600519\r\n0000001\r\n`。

## 3. 已知边界

- 文件是完整替换：监控列表只接受 EQUITY，原 `1999999` 指数条目会被移除；
  需要保留指数条目时不要启用镜像。
- 含 BJ 的列表整体失败，不静默丢条目（块文件 BJ 前缀未证实）。
- 写入成功不等于客户端已刷新：必须完全重启 TDX；Ctrl+R 无效，
  重启后客户端自行重建 `zxgmore.dat`。
- 未设置 `MAGIC_TDX_WATCHLIST_HOME` 时行为与之前完全一致。

## 4. 部署与联调（2026-11-16）

- 部署提交 `4cdf874d097a998ce60302026c0653dd0ce44b68`；监听 PID 7440（重启后）。
- 身份：`0.2.0` / `4cdf874d...` / `3ee2cd2d...` / `24a90c46...`，GetHealth 四字段一致。
- 运行时 `start.ps1` 增加 `MAGIC_TDX_WATCHLIST_HOME=C:\new_dfcf_v6`；备份目录
  `bin.backup-e1d3f0ee`。
- 端到端：临时把镜像目标指向 scratch 目录，`SetWatchlist` 传入当前 9 只监控标的
  （响应 `unchanged`），scratch 的 `zxg.blk` 被替换为 9 条并生成备份；随后恢复真实目录并重启，
  启动流程不改写 `C:\new_dfcf_v6` 的自选股。
- `RealtimeQuotes` 600396 实测 `complete=1`，`selected_provider=Tencent`。
- 未生成新 client bundle：proto 未变、contract_sha256 未变，Mac 身份钉住已放开。

## 5. 镜像日志与端到端落盘（2026-11-23）

- 提交 `8c8201a1ca59d3c3a2ca27e031e8b75f0b4c41ac`：镜像成功后记录
  `event=watchlist_mirrored request_id=… path=… instrument_count=…`。
- 端到端：调 `SetWatchlist`（当前监控 9 只，响应 `unchanged`）→ `zxg.blk` 由 5 条变 9 条、
  生成备份、日志出现 `watchlist_mirrored ... instrument_count=9`。
- 身份：`0.2.0` / `8c8201a1…` / `3ee2cd2d…` / `3e527b3e…`；PID 15672；备份 `bin.backup-24a90c46`。
- 未重建 client bundle（proto 未变，Mac 身份钉住已放开）。

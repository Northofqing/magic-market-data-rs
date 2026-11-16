# TDX 终端自选股写接口 Gate A 设计（条件性）

状态：D1b 已拍板（2026-11-16）：复用 `SetWatchlist` 镜像写，无 proto 变更；§3.1 的独立 RPC 仅作备选，未实施  
问题 op：不是 `Operation` 枚举成员；拟新增 1 个写方法（名称随拍板，不预占）  
范围：修改本地 TDX 终端 `T0002/blocknew/zxg.blk`（自选股），不含行情/账户

## 1. 问题与依据

操作员要“外部传入股票编号，修改 TDX 自选列表”。本地已经实现并实测：
`tools/ops/tdx_watchlist.py`（`list` / `add` / `remove` / `--dry-run` / `--tdx-home`），
写入 `zxg.blk` 后完全重启客户端可见；`zxgmore.dat` 由客户端自动重建，工具不写它。
证据：`docs/integrations/2026-11-16-terminal-watchlist-rpc-gate-a-design.md` 的实测记录见 §2。

因此本设计只在“远程消费方（例如 Mac）必须在无人值守下修改 Windows 终端自选股”时
才值得进入 Gate B。若只是本机脚本/操作员改，本地 CLI 已覆盖，不需要合同变更。

## 2. 现状核实（逐项证据）

### 2.1 服务端目前只有只读查询

- `MarketDataService` 的全部 RPC 都是 `QueryRequest -> QueryResponse`
  （`crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto:327-393`）。
- `READ_OPERATIONS` 恰好 67 个只读操作，并有长度断言
  （`crates/magic-market-grpc-contracts/src/lib.rs:272`）。
- 写操作不存在“Operation 枚举 + capability”入口；新增写 RPC 不进入该枚举。

### 2.2 已存在同名概念，但语义不同

- `MarketEventService`（`market.proto:396`）已有 `rpc SetWatchlist(SetWatchlistRequest) returns
  (SetWatchlistResponse)`（`:400`；消息在 `:264-274`）。
- 它配置的是**监控事件订阅**的 watchlist，通过 `AgentConfigureWatchlist` 下发给
  TDX agent（`market.proto:308-318`），不写终端 `zxg.blk`。
- 新接口必须换名（例如 `SetTerminalWatchlist`）并单独定义，不能复用或重载
  `SetWatchlist`，否则两个“自选列表”会永久混淆。

### 2.3 文件规则已被本机实测

- 路径：`<install>\T0002\blocknew\zxg.blk`；每行 `<market><6 位代码>`，CRLF、ASCII；
  市场前缀 `1`=上海、`0`=深圳；`1999999` 是普通条目（上证指数），不是文件头。
- 本机两个安装：`C:\new_tdx64`（V7.73）与 `C:\new_dfcf_v6`（国泰君安），
  同名文件不同内容；必须显式指定目标。
- 写入 `zxg.blk` 后 **Ctrl+R 无效**，必须完全退出并重启客户端才会重读。
- 重启后客户端自动把 `zxgmore.dat` 从 80 字节/条补齐：
  new_tdx64 1→2 条，new_dfcf_v6 4→5 条，市场前缀逐条匹配。工具不得写 `zxgmore.dat`。
- 北京市场前缀（0/1/2）未证实；实测工具对 BJ 直接拒绝，不猜。

### 2.4 本地实现已经具备的安全规则

`tools/ops/tdx_watchlist.py` 已实现：严格 ASCII 解码、逐行校验、重复去重、
拒绝未知行、同目录临时文件 + `fsync` + `os.replace`、写入前
`watchlist-backups/zxg-<时间戳>.blk` 备份、运行中客户端警告。

## 3. 拟议变更（条件性，拍板后才进入 Gate B）

### 3.0 复用现有 SetWatchlist（D1b，无 proto 变更）

现有 `SetWatchlist` 已经接收 `EQUITY:SH|SZ|BJ:code` 列表并校验上限/重复
（`crates/magic-market-grpc-contracts/src/lib.rs:205-245`），Mac 已经在调用它。
如果 TDX 自选股本来就应当等于监控 watchlist，最便宜的做法是给它加一个本地镜像写：

1. 服务端配置 `MAGIC_TDX_HOME` 且 `MAGIC_TDX_MIRROR=1` 时才启用；默认关闭。
2. 校验通过后、下发 agent 命令前，把 SH/SZ 条目映射成 `1<code>` / `0<code>`，
   按本地工具同样的规则原子写 `zxg.blk`（备份、临时文件、fsync、回读哈希）。
3. 本地写失败或列表含 BJ（前缀未证实）→ 本次调用整体拒绝，revision 不前进、
   agent 不收到命令，避免“监控列表已变、终端文件没变”的半状态。
4. 本地写成功后继续现有 revision/agent 流程；响应字段不变，文档说明镜像开启时
   自选股也已被替换，客户端需完全重启 TDX 才能看到。
5. 不写 `zxgmore.dat`，不重启 TdxW。

代价与冲突：
- 语义耦合：每次 Mac 改监控列表都会覆盖人工维护的 TDX 自选股，反之不会自动同步。
- BJ 冲突：监控 watchlist 允许 BJ，`zxg.blk` 的 BJ 前缀未证实；镜像开启时含 BJ 的
  SetWatchlist 会整体失败，这是显式拒绝而不是静默丢条目。
- `SetWatchlist` 目前要求有活跃 agent（`events.rs:290-292`），而写文件本身不需要；
  镜像模式下保留该前置条件。
- 无 proto/消息变更，`contract_sha256` 不变，Mac 客户端不用改；只换二进制和配置。

### 3.1 新增独立方法（D1c）

推荐在 `MarketEventService` 增加一个方法（与既有 `SetWatchlist` 并列）：

```proto
message SetTerminalWatchlistRequest {
  RequestContext context = 1;
  // SH:600519 / SZ:000001；大小写不敏感，服务端规范化。
  repeated string instruments = 2;
  // REPLACE 是唯一推荐语义；ADD/REMOVE 仅在 D2 选择时出现。
  TerminalWatchlistMode mode = 3;
}

message SetTerminalWatchlistResponse {
  string request_id = 1;
  uint32 written = 2;
  bool changed = 3;
  bool client_restart_required = 4;
  string backup = 5;        // 相对 blocknew 的备份文件名
  string content_sha256 = 6; // 写入后回读的 zxg.blk 哈希
}

service MarketEventService {
  // ...
  rpc SetTerminalWatchlist(SetTerminalWatchlistRequest)
      returns (SetTerminalWatchlistResponse);
}
```

不新增 `Operation` 枚举值，不进入 `READ_OPERATIONS`，不在 `GetCapabilities` 中出现；
客户端从 proto/bundle 知道方法存在。若 D6 选择能力发布，再单独扩展 `CapabilitiesResponse`。

### 3.2 语义

- 目标终端由服务端配置决定（例如 `MAGIC_TDX_HOME`），请求不携带文件路径，避免路径注入。
- `REPLACE`：用请求列表完整替换 `zxg.blk`；列表去重、保持请求顺序。
- `changed=false` 时**不写文件、不建备份**，直接返回当前哈希（幂等）。
- 服务端**不重启、不结束** TdxW 进程；响应只给 `client_restart_required=true`。
- 永远不写 `zxgmore.dat`、`blocknew.cfg`、`gs_bak/`。

### 3.3 校验与错误

- 单条格式 `SH|SZ:6位数字`；BJ 返回 `INVALID_ARGUMENT`（前缀未证实）。
- 列表上限：暂定 1..=500（TDX 实际上限未证），超限 `INVALID_ARGUMENT`。
- 现有文件存在无法识别的行、非 ASCII、CRLF 异常 → `FAILED_PRECONDITION`，不改写。
- 配置的 `MAGIC_TDX_HOME` 不存在或无 `zxg.blk` → `UNAVAILABLE`。
- 写入失败/回读哈希不一致 → `INTERNAL`，保留备份并记录。

### 3.4 并发与幂等

- 进程内一个互斥锁串行化所有终端写操作；第二个并发请求等待有界时间，
  超时返回 `RESOURCE_EXHAUSTED`，不并发写同一个文件。
- 同一内容重复请求返回 `changed=false`；不同内容才备份与写入。

### 3.5 安全

- 沿用现有 mTLS + bearer；不新增端口、不新增 HTTP/TLS 依赖。
- 写操作能清空自选股，备份是唯一恢复路径；D7 决定保留策略。
- 请求与响应都不回传绝对路径，避免泄露本机目录结构。

## 4. 影响面与风险

| 项 | 影响 | 处理 |
| --- | --- | --- |
| proto | 新增消息与方法；`contract_sha256` 翻转 | 新 descriptor、client bundle、Mac 重新生成客户端 |
| contracts | `READ_OPERATIONS` 不变（写方法不是 Operation） | 合同测试确认 67 不变 |
| server | `events.rs` 增加 impl；`main.rs` 服务注册不变（同一 service） | 单测 + 真实文件路径测试 |
| 配置 | 新增 `MAGIC_TDX_HOME`（或配置文件） | 部署文档、启动参数、缺失时 typed `UNAVAILABLE` |
| Mac | ExternalV1 传输表是闭合的，必须新增方法调用臂 | 正例 + 负例联调，旧客户端不受影响 |
| 安全 | 同一 bearer 可清空自选股 | 备份 + 审计日志；D8 决定是否单独写 token |
| 运行 | 客户端必须重启才生效 | 响应显式 `client_restart_required`；不代重启 |
| 回滚 | 文件备份可恢复；二进制回滚不影响文件 | 备份命名与保留策略见 D7 |

## 5. 决策点

你要定的是：这个写接口值不值得为远程消费方存在，以及它的语义边界。

D1 接口落点  
a) 暂不立项：本地 CLI 已覆盖，等真实远程消费方出现  
b) 扩展现有 `SetWatchlist`：成功时同步写 `zxg.blk`，无 proto 变更（推荐，若两份列表应始终一致）  
c) 新增独立 `SetTerminalWatchlist` 方法（本设计 §3.1；两份列表彼此独立）  
d) 新建独立 `TerminalControlService`（边界更干净，接线更多）  

D2 写入语义  
a) 只做 REPLACE，完整幂等（推荐）  
b) REPLACE + ADD + REMOVE 三种模式  
c) 只做 ADD（无法删减，不推荐）  

D3 目标终端  
a) 服务端配置单一 `MAGIC_TDX_HOME`（推荐）  
b) 请求携带 target id，支持多终端（需要目标注册表）  
c) 运行时自动发现（拒绝：本机已有多安装，歧义无法 fail-closed）  

D4 客户端重启  
a) 只返回 `client_restart_required`，不代重启（推荐）  
b) 服务端结束并重启 TdxW（破坏用户会话，拒绝）  

D5 上证指数哨兵 1999999  
a) 当普通条目，REPLACE 不保留（推荐）  
b) 服务端自动保留，调用方不可删除  

D6 能力发布  
a) 不扩展 `GetCapabilities`，客户端按 proto/bundle 调用（推荐）  
b) 扩展 `CapabilitiesResponse` 增加写能力条目（合同更大）  

D7 备份保留  
a) 每次 changed 写都备份，保留最近 20 份（推荐）  
b) 不限制  
c) 不备份（拒绝）  

D8 授权  
a) 沿用现有 mTLS + bearer（推荐，私有网络）  
b) 单独写 token/scope（更强，需新配置与轮换）  

## 6. 未验证项

- TDX 自选股条数上限未验证；500 只是设计上界。
- 北京市场前缀未验证（工具与接口都拒绝）。
- 客户端在“下次编辑自选股”时是否会覆盖外部写入：尚未观察到覆盖，也未证明不会。
- Mac 是否真的需要远程改 Windows 终端自选股：目前没有消费方证据。
- 监控 watchlist 与 TDX 自选股是否应始终一致：这是 D1b 成立与否的业务前提，未验证。
- `zxgmore.dat` 的内部字段语义未解码；当前结论仅到“客户端会自行重建”。

## 7. 价值评估与拆分

- D1b 复用 SetWatchlist：成本最低——不动 proto、不动 Mac 客户端，只换二进制和配置；
  前提是“监控列表 = TDX 自选股”这个业务判断成立。若两份列表可能不同，它会互相覆盖。
- 本地 CLI（已完成、未提交）：零合同成本，覆盖本机脚本与操作员。
- 本 Gate A（写 RPC）：只在 Mac 需要无人值守修改时产生价值；代价是 proto/descriptor、
  bundle、Mac 传输表、配置项和一条可清空自选股的写路径。
- 若立项，拆分：D1 拍板 → proto/消息 → events.rs 实现与文件规则（复用本地工具语义）
  → 配置与错误合同 → Mac 正负例 → bundle/部署。
- 不承诺跨终端同步、不承诺客户端立即刷新、不把 `zxgmore.dat` 纳入写范围。

## 8. 拍板与实施记录

- 2026-11-16：确认“监控 watchlist 与 TDX 自选股应始终一致”；D1b 拍板，按 §3.0 实施
  （复用 `SetWatchlist`，无 proto/新方法）。实现见 `crates/magic-market-grpc-server/src/events.rs`
  与 `main.rs` 的 `MAGIC_TDX_WATCHLIST_HOME`，规则见 BR-075；Gate C 证据见
  `docs/evidence/2026-11-16-terminal-watchlist-mirror/README.md`。
- §3.1 的独立 `SetTerminalWatchlist`（D1c）未实施，保留为两份列表需要分开时的备选。

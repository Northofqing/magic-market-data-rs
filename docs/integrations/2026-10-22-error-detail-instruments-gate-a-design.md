# Gate A 设计：`ErrorDetail.instruments`（2026-10-22）

状态：待批准（决策点见 §5，按编号拍板后进入 Gate B）
问题 op：无（`ErrorDetail` 字段扩展，不新增 op，编号不预占）
关联：Mac 侧 `handoff-windows-externalv1-20261022-macreply.md` §2（operator 已明确要 `repeated string instruments = 12`）

## 1 问题与依据

Mac 的行情失败处理是生产路径：批次被整批拒绝 → 剔除缺价标的 → 重试。目前只能从
gRPC status message 的尾串（`…N instrument(s): 600396,603915`）里解析代码，或做二分隔离
（失败时调用量翻倍）。他们不想长期依赖文案，要求在 `ErrorDetail` 里给结构化列表。

本文回答三件事：字段语义、列表从哪来、以及这次改动会牵动哪些层。

## 2 现状核实（逐项引行号）

| 事实 | 锚点 |
|---|---|
| `ErrorDetail` 现有字段 1..11，**12 空闲**，追加是后向兼容的 | `crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto:174-186` |
| 三个行情臂在报错前**已经算出完整缺价列表**（Sina `untraded: Vec<&str>`） | `crates/magic-sina-rs/src/lib.rs:694-706` |
| Sina 变体只收字符串，列表当场被格式化丢弃 | `crates/magic-sina-rs/src/lib.rs:51`、`:699-704` |
| Sina 另有单标的兜底（扫过后不可能走到） | `crates/magic-sina-rs/src/lib.rs:708` |
| Tencent 同样先扫全批，再格式化 | `crates/magic-tencent-rs/src/lib.rs:884-894`、`:53` |
| Tencent `Price::new` 失败时的单标的兜底也走同一变体 | `crates/magic-tencent-rs/src/lib.rs:896-900` |
| TDX 侧 `untraded: Vec<String>` 同样被格式化 | `crates/magic-tdx-rs/src/adapter.rs:1401-1412`、`crates/magic-tdx-rs/src/error.rs:18` |
| 服务层 `ProviderFailureKind` 是 unit variant，列表无处安放 | `crates/magic-market-service/src/lib.rs:812-819` |
| `ServiceError::ProviderFailure` 只有 `provider_reason: String` | `crates/magic-market-service/src/lib.rs:975-980` |
| 分类（rejected / no_last_traded_price / retryable=false） | `crates/magic-market-service/src/lib.rs:712-721` |
| 三个 provider → service 的映射点 | `crates/magic-market-composition/src/grpc_production.rs:6201-6206`（Sina）、`:6517-6521`（TDX）、`:6535-6539`（Tencent） |
| gRPC 层 `reason_code`/消息组装（消息尾串在此拼） | `crates/magic-market-grpc-server/src/app.rs:1087-1092`、`:1108-1112` |
| `ErrorDetail` 两处构造：internal 兜底 / 主路径 | `crates/magic-market-grpc-server/src/app.rs:1242-1254`、`:1263-1281` |
| 行情请求是 1..=60 只唯一标的 | `docs/integrations/grpc-external-api.md:605` |
| `provider_attempts` 的有界规则（新字段应遵守同样的有界精神） | `docs/business_rules.md:1272` |

结论：列表在三个 provider 里都是**现成的**，缺的只是把它带到边界；不需要解析文案，
也不存在来源缺口。

## 3 拟议变更

### 3.1 合同（proto）

    message ErrorDetail {
      …
      repeated ProviderAttemptDetail provider_attempts = 11;
      repeated string instruments = 12;   // 新增
    }

语义（拟）：

- 只在 `reason_code = no_last_traded_price` 时非空；其它失败保持空列表（不写占位）。
- 内容是**整批全部缺价标的**，纯 6 位代码（交易所由请求上下文已知，不重复进字段）。
- 顺序 = 请求顺序；去重（请求本身已限制唯一，仍按防御处理）。
- 空列表 = 不适用。正常成功响应没有 `ErrorDetail`，所以不会出现「空列表=全部正常」的歧义。
- 消息文本**保持不变**（`no last-traded price for one or more instruments: N instrument(s): …`），
  文本与字段由同一份列表生成。

### 3.2 数据面（三个 provider）

`NoLastTradedPrice(String)` 改为携带列表，文案由 `Display` 从列表生成（与今天同一格式），
确保「文案从列表来」而不是「列表从文案来」。四个构造点 + 三个变体定义。

### 3.3 服务层

`ServiceError::ProviderFailure` 增加 `instruments: Vec<String>`（缺省空）。
`ProviderFailureKind` 保持 unit（不失去 `Copy`）。构造点共 6 处非测试
（`grpc_production.rs` 3、`app.rs` 3）+ 46 处测试字面量，编译器穷举，机械补齐。

### 3.4 gRPC 层

主路径 `ErrorDetail` 填 `instruments`；internal 兜底保持空列表。

## 4 影响面与风险

| 层 | 变更 | 说明 |
|---|---|---|
| proto / descriptor | 新增字段 12 | **`contract_sha256` 会变** → 必须重建 client bundle；Mac 需用新 bundle 重新生成客户端并（若仍钉住）重钉 |
| 3 个 provider crate | 变体携带列表 | 现有断言按 `message.contains(...)` 写，改后仍通过（文案格式不变） |
| service | `ProviderFailure` 加字段 | 6 处 src + 46 处测试字面量 |
| composition | 3 处映射带上列表 | 其余构造点填空 `Vec::new()` |
| grpc-server | 2 处 `ErrorDetail` 构造 | internal 兜底为空 |
| 文档 | `grpc-external-api.md` 的 ErrorDetail 段、README 部署记录 | 不新增 op，不改 RPC/handler 计数 |
| 规则 | `business_rules.md` 增加一条：该字段仅在 `no_last_traded_price` 填充、≤请求标的数、不含交易所前缀、不改变终态 | 与 1272 行的有界精神一致 |
| 协调 | bundle 版本 +1，四字段随交付 | Mac 侧身份钉住已放开（2026-10-18），但 bundle 仍是记录载体 |

风险与对策：

- 文案与字段漂移 → 都由同一份列表生成，并加一条回归测试断言二者一致。
- 顺序不稳定 → provider 侧按请求顺序收集（今天 Sina/Tencent 已按请求序；TDX 按返回序，
  实现时统一改为请求序）。
- 数量膨胀 → 请求上限 60，字段天然有界；超限不截断（fail-closed，不存在这种情况）。
- 老客户端 → 未知字段被忽略，行为不变。

## 5 决策点

**D1 列表从哪来**
(a) `NoLastTradedPrice` 变体携带 `Vec<String>`，文案由 Display 生成（**推荐**：文案与字段同源，
    provider 侧本就是现成列表）；
(b) 服务边界解析 `provider_reason` 文案（0 处 provider 改动，但把文案格式变成合同）；
(c) 不做字段，维持文案解析（Mac 侧已明确不要）。

**D2 字段填充范围**
(a) 仅 `no_last_traded_price`（**推荐**：其它 kind 没有标的语义）；
(b) 所有 `ProviderFailure` 尽力填（必须为每个 kind 定义「涉及的标的」，语义会含混）。

**D3 元素形状**
(a) 纯代码 `"600396"`（**推荐**：交易所已在请求里，重复无益）；
(b) 带后缀 `"600396.SH"`（跨源更自描述，但与请求身份不一致）。

**D4 顺序与重复**
(a) 请求顺序 + 去重（**推荐**：调用方按请求序剔除即可）；
(b) 升序 + 去重。

**D5 是否同批扩展到 attempt 级**
(a) 不做，v1 只做顶层（**推荐**）；
(b) `ProviderAttemptDetail` 也加 `repeated string instruments`（路由多臂时每臂的列表不同，
    价值更高但改动面翻倍）。

## 6 未验证项（不写成结论）

- **线上正例样本**：今天没有抓到可复现的停牌票（09:10 的 600519 属竞价前窗口），
  Gate C 需要在 09:15–09:25 竞价窗口或已知停牌票上取一次真响应，确认字段内容与文案一致。
- **Mac 生成客户端**：他们对字段 12 的解码未验证，需要在 bundle 更新后由他们重新生成。
- **最坏帧大小**：60 码 × 7 字节 + 长度前缀约 <1 KiB，未实测（descriptor 与消息上限远未触及）。
- **`provider_attempts` 既有断言**：加字段后需重跑 composition 的 46 处测试确认无隐含依赖。

## 7 价值评估与拆分

- 直接收益：Mac 去掉二分隔离（失败时省一半调用），且不再依赖文案。
- 最小可交付：D1a + D2a + D3a + D4a（一批）；D5 后续独立评估。
- 不做也能用：文案解析可行（Mac 暂用二分），所以本项是**优化**而非阻塞；但它已由
  operator 拍板要做，故按合同变更立项。

## 8 拍板与实施记录

拍板（2026-10-22，Mac 侧 `handoff-windows-externalv1-20261022-gatea-decision.md`）：

- **D1a** 变体携带 `Vec<String>`，文案由 Display 从列表生成。
- **D2a** 仅 `no_last_traded_price` 填充。
- **D3a** 纯 6 位代码。
- **D4a** 请求顺序 + 去重。
- **D5a（延后）** v1 只做顶层，attempt 级后续独立评估。

对端三条补充要求，已并入实现：

1. **臂归属写死**：顶层 `instruments` = 最终失败臂的列表，不合并、不用首臂
   （实现在 `crates/magic-market-service/src/lib.rs` 的行情竞速收尾；规则文本 `BR-074`）。
2. **交付附 Gate C 真实样本**：需要一次真实的 `no_last_traded_price` 全响应（message + 字段）。
3. **文案逐字节不变**：`no last-traded price for one or more instruments: N instrument(s): a,b`
   与加字段前一致；对端在字段上线前继续二分兜底。

实施（Gate B，2026-10-22）：

- proto：`ErrorDetail.instruments = 12`；`magic-market-core` 新增
  `UntradedInstruments`（请求序去重、`Display` 即 wire reason 文本）。
- 三臂错误载荷改为 `UntradedInstruments`；`ServiceError::ProviderFailure` /
  `ProviderRouteFailure` 各带 `instruments`；竞速收尾按最终臂取列表。
- gRPC 边界：`status_from_error` 从同一错误取列表，`ErrorDetail.instruments` 填充；
  internal 兜底为空。
- 规则：`docs/business_rules.md` BR-074；文档：`grpc-external-api.md` 的 ErrorDetail 段。
- 测试：core 两条（顺序/去重、空与逗号拒绝）、gRPC 两条（`ProviderFailure` 与
  `ProviderRouteFailure` 的字段与文案一致性）。
- 待办（Gate C/D）：竞价窗口真实样本、bundle 重建（`contract_sha256` 会变）、部署身份记录。

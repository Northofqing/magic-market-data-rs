# Gate A 设计：有界新闻发现上 wire（NewsDiscovery）（2026-10-16）

状态：待批准（决策点见 §5，按编号拍板后进入 Gate B）

问题 op：拟新增 1 个 op（现合同 67 个 op；66=`TradingCalendar`，67=`QualifiedTradingFacts`；下一个可用号为 68，占号随拍板后的合同变更执行，本设计不预占）。不改任何既有 op 的请求/记录 schema；唯一 proto 变更是新增 RPC 自身与其枚举值。

---

## 1. 问题与依据

- 2026-10-16 用户答复（已记入 news-coverage 设计 §12 的 D6）：下游用途＝以新闻做产业链分析与行情分析、筛选可投资标的。
- 该用途缺的不是数据源，而是**查询面**：`search_recent_news`（按实体别名在已准入的有界窗口里找新闻）已经实现、已有测试、已有 example，但 `magic-market-service` 与 `magic-market-grpc-server` **零引用**——gRPC 调用方拿不到（news-coverage 设计 §2.2 已核实）。
- 现状下下游只能逐源调 `GlobalNews`（8 次调用）再自建匹配——而匹配语义（边界感知子串、1–4 组别名合取）是本仓已定义、已在 BR-066 边界内的东西，下游复刻一遍既重复又易漂移。
- 本设计只做"把既有的、规则内的发现层原样暴露到 ExternalV1"，**不扩语义、不加源、不动任何记录的字段**。

## 2. 现状核实（2026-10-16，逐项引代码）

### 2.1 `search_recent_news` 的精确语义（content_discovery.rs:230-328）

- 逐源串行：对 `NEWS_SOURCES`（:23-32，硬编码 8 源）逐源过滤「`GlobalNews` + repository_admitted + runtime_available」（:244-251），否则跳过。
- 每源一个 `GlobalNews { limit: 20 }` 命令；对返回严格校验：provider 身份一致、repository_admitted、complete、records ≤ 20（:264-270），不满足即 `FailedPrecondition`。
- 记录逐条 `parse_record`（`GLOBAL_NEWS_RECORD_SCHEMA = "magic.market.news_item"` v2；grpc_production.rs:99/:152），要求 title、url 非空（:275-278）。
- 匹配：`EntityQuery`（:36-60；1–4 组合取、组内 1–8 个别名、别名 trim 后 1–80 字符、统一小写）对 `title`+`summary`+`content` 拼接文本做大小写不敏感、**ASCII 字母数字边界感知**的子串匹配（:69-98）。
- 候选结构 `NewsCandidate { provider, title, url, record: CanonicalPayload }`（:169-174）——**原始记录连同证据原样保留**。
- 页结构 `DiscoveryPage { scope: LatestPerSource{limit:20}, status, sources, candidates }`（:161-167）；`SourceOutcome::Inspected{provider,records,source_complete} | Failed{provider,error}`（:139-151）；`DiscoveryStatus::{AllSourcesInspected, PartialSourceFailure, NoSourceSucceeded}`（:153-159）。
- 0 个可尝试源 → typed `Unsupported`（:309-314）；全源失败 → `Ok` 页 + `NoSourceSucceeded`（不伪装成空结果）。
- 测试与 example：`tests/internal/content_discovery_tests.rs`（:438/:455/:465/:584 等）；`examples/content_discovery.rs`（已对 production_operation_registry 可跑）。

### 2.2 规则已经把这层语义定死（BR-066，business_rules.md:1274-1297）

1. 候选只能来自「已准入的有界源窗口」；
2. 新闻查询每源至多检查 20 条，**并且必须报告每个被尝试源的成/败；失败源绝不能被表示为「零条命中」**；
3. 标题派生的标签只是「发现候选」，不是已核实的事件/金额/日期/来源类别；
4. 原始规范载荷与源证据保留；**跨源记录不得包装成一个伪造的原子 `DataBatch`**；
5. 这些有界窗口的结果**不主张完整历史或全市场覆盖**。

结论：上 wire 不需要发明新语义，只需要把上述语义如实投影到响应里。规则文本的补充点见 §5 D7。

### 2.3 字段匹配的事实（D1b 的后果）

- 当前 6/8 个 `GlobalNews` 源的 `summary`/`content` 恒空（news-coverage 设计 §2.1）——拼接匹配在这些源上**等价于标题匹配**，语义不变。
- D1b 选择的是「字段图写进 scope 文案」（人读），不是机读的结构化能力位；因此「按源能力选择匹配字段」在现有能力面上不可实现。本设计维持 title+summary+content 拼接（语义等价），并在合同文档里写明。

### 2.4 新增一个 op 的既有先例（ce7cb59，TradingCalendar = 66）

该批共动 23 个文件，即「加一个 op」的标准面：

- `crates/magic-market-grpc-contracts/proto/magic/market/v1/market.proto`（新 RPC + 枚举值）；
- `crates/magic-market-grpc-contracts/src/lib.rs`（READ_OPERATIONS +1；长度断言在 :271）；
- `crates/magic-market-service/src/lib.rs`（Operation 枚举 +1；define_operations!，:18 起）；
- `crates/magic-market-grpc-server/src/app.rs`（grpc_operation 映射 :684/:751）；
- `crates/magic-market-composition/src/grpc_production.rs`（注册 + 句柄 + 覆盖测试）；
- 规则与文档（business_rules.md、grpc-external-api.md 计数与 op 表、新合同文档、README）；
- 证据（live 探针 ×2 + 串行探针 ×3、证据文档、台账行）；
- 协调注记（原文）："the new RPC changes contract_sha256; consumers keep failing closed on the old bundle until the counterpart regenerates the client bundle and freezes the new four fields."

## 3. 拟议变更（拍板后实施）

### 3.1 合同面

- proto：新增 RPC（建议 `NewsDiscovery`）+ 枚举值（下一个可用号 67）；
- `READ_OPERATIONS` +1（长度断言更新）；
- `Operation::NewsDiscovery` +1；app.rs 映射 +1；
- 请求 schema：`magic.market.news_discovery.request` v1（建议名，随 D2）；
- 响应：单记录页 envelope（见 3.3），record schema 建议 `magic.market.news_discovery_page` v1。

### 3.2 请求形状（与 EntityQuery 一致，不增不减）

```json
{ "groups": [ ["贵州茅台", "600519", "茅台"], ["产业链", "供应链"] ] }
```

- 1–4 组 × 每组 1–8 别名 × 每别名 trim 后 1–80 字符；越界在 Provider 调用前 typed `InvalidRequest`（复用 `EntityQuery::new` 的拒绝文案）。
- v1 不做分页 / 日期区间 / 单源过滤 / 自定义 limit（每源窗口固定 20，BR-066 已钉）。

### 3.3 响应形状（推荐：单记录 envelope）

```json
{ "scope": "LatestPerSource{limit:20}",
  "status": "AllSourcesInspected | PartialSourceFailure | NoSourceSucceeded",
  "sources": [ {"provider": "Cailianpress", "records": 20, "source_complete": true},
               {"provider": "Jin10", "error_category": "provider_unavailable"} ],
  "candidates": [ {"provider": "Cailianpress", "title": "...", "url": "...",
                   "record": { "…原始 news_item v2 及其 evidence…" }} ] }
```

- 为什么单记录：批次级头只有固定字段、没有自定义槽位；一个批次内混多 record schema 没有先例（BR-066 又禁止把跨源记录合并成「伪造原子批」）。单记录 envelope 是「严格一个 schema」下唯一能同时表达 sources[] + candidates[] 的形态。
- 备选（记录流 = candidates、源结果放批级）被否决：批级无可扩展字段，且失败源的结果无处安放（BR-066 要求逐源报告）。
- 溢出语义：envelope 超过部署 payload 预算（现 512 KiB，`start.ps1 --max-payload-bytes 524288`）→ typed `ResourceExhausted`，**不截断**（与研报 PDF 同型——2026-10-16 实测先例）。
- 0 可尝试源 → typed `Unsupported`（沿用内部语义）；全源失败 → 仍返回 envelope 的 `NoSourceSucceeded`（已尝试、逐源报告，符合 BR-066）。

### 3.4 源枚举动态化（同批修掉「双枚举」）

- `NEWS_SOURCES`（硬编码 8 元素）改为从 `gateway.capabilities()` 动态枚举 `GlobalNews` 源（复用现有过滤逻辑 :245-251），消除「新增源忘改数组则静默跳过」的漂移（news-coverage 设计 §5.5）。
- 加一致性回归测试：动态枚举结果 = 当前 8 个已准入运行源。

### 3.5 规则与文档

- 新增 BR-071（见 D7），把 op 的对外边界写成规则（引 BR-066）；
- `grpc-external-api.md`：RPC 计数 66→67、「至少一个 handler」计数 64→65、op 列表与 schema 表；
- 新合同文档 `docs/integrations/grpc-news-discovery.md`（请求界、响应字段、失败语义、尺寸上限、示例）；
- README 同步。

### 3.6 明确不做（避免重复劳动）

- 不暴露正文/描述（BR-031/042/030 等维持）；
- 不存储、不缓存、不建索引（BR-031）；
- 不开新闻语义检索频道（BR-066 维持）；
- 不做跨源合并排序（每源内维持源侧严格最新在前；跨源不排序）；
- v1 不带日期区间 / captured_through（留作 v2 候选）；
- `discover_disclosures`（公告发现）本次不上 wire（单独设计）。

## 4. 影响面与风险

| 变更 | 涉及文件 | 风险 |
| --- | --- | --- |
| 新 op（proto 枚举+RPC） | market.proto、contracts READ_OPERATIONS、service、grpc-server app.rs | 中：**contract_sha256 变化 → Mac 侧对旧 bundle fail-closed，需重生成 client-bundle + 重钉**（ce7cb59 同款协调注记） |
| composition 句柄 + envelope 序列化 | grpc_production.rs、content_discovery.rs | 低-中：8 源串行延迟；envelope 尺寸上限（fail-closed） |
| 源枚举动态化 | content_discovery.rs | 低：行为等价（现状 8 源全 runtime-available）；加回归测试 |
| 文档/规则 | BR-071、grpc-external-api.md、新合同文档、README | 低 |
| 证据 | 新 live 探针（见 §6） | 低 |

无新 HTTP/TLS 依赖；无新 provider；不触 admissions.tsv 的 provider 台账行（该 op 无单一 provider 身份——组合级）。

## 5. 决策点（按编号拍板）

**D1 — 出口形态。**
- (a) 新增一个组合级 op（推荐：形状、失败语义、证据全部现成；BR-066 已把语义定义在 composition 层）；
- (b) 复用 `GlobalNews` 加参数（否：GlobalNews 是单源请求，发现层是组合语义）；
- (c) 维持内部不下发（现状——等于 D6 的回答不落地）。

**D2 — 命名。** op 名（推荐 `NewsDiscovery`；备选 `ContentDiscovery`、`RecentNews`）；请求 schema `magic.market.news_discovery.request` v1；记录 schema `magic.market.news_discovery_page` v1。（最终名随拍板，不预占。）

**D3 — 请求界。** 与 EntityQuery 完全一致（1–4 组 × 1–8 别名 × ≤80 字符）？是否允许可选 sources 过滤（建议否——BR-066 语义是「全部尝试并逐源报告」）。

**D4 — 响应形状。** 单记录 envelope（推荐）；溢出 = typed 拒绝不截断（推荐）。

**D5 — 源枚举。** 动态化（推荐）vs 维持硬编码。

**D6 — 全源失败 / 0 源语义。** 全源失败 = 显式状态 `NoSourceSucceeded`（推荐）＋ 0 可尝试源 = typed `Unsupported`（沿用内部语义）。

**D7 — 规则文本。** 新增 BR-071（推荐：引 BR-066 并将 op 边界写清——请求界、单记录页、逐源报告、失败源≠零命中、原载荷+证据内嵌、匹配为候选非事件、无历史/全市场声称、尺寸溢出 fail-closed）vs 只在 BR-066 补一句。

**D8 — `discover_disclosures` 是否同批。** 不同批（推荐），独立设计。

## 6. 未验证项（Gate C 前不写成结论）

1. **召回率**：8 源 × 20 窗口对真实产业链词的命中覆盖未实测。Gate C 需跑 bounded live 探针（建议词例：一条宽词「半导体」、一条「行业+个股」组合、一条无命中反例），记录逐源 records 与命中数。探针可基于 `examples/content_discovery.rs`（已对 production registry 可跑）扩一个只读探针。
2. **端到端延迟上界**：8 源串行 + 每源超时（provider_timeout）下的最坏延迟未测；需在部署配置里确认该 op 的 deadline 归属。
3. **envelope 最坏尺寸**：160 候选 × 内嵌记录 × 512 KiB 预算的关系未量测（验证「溢出即拒绝」策略是否够用）。
4. **组合级 op 的批头字段取值**：`selected_provider`/`admission` 在无单一 provider 的组合 op 上没有先例——Gate B 定案（建议：selected_provider 留空、admission=1）。
5. **下游对跨源候选排序的期望**：Mac 侧消费方式未确认（本设计定为「不跨源排序」）。

## 7. 价值评估与拆分

- 为什么值得做：D6 直接对口（产业链/选股查询面）；零新源、零存储、零语义扩张，全部在既有 BR-066 边界内；把已实现资产（含测试与 example）变成可用接口；顺带消灭双枚举漂移。
- 不做它的代价：Mac 侧逐源 8 次调用 + 自建匹配（重复实现 + 漂移风险）。
- 拆分（按 Gate 顺序）：
  1. 合同批次（proto / READ_OPERATIONS / Operation / app.rs + 长度测试）；
  2. composition 批次（句柄 + envelope + 动态枚举 + 合同/行为测试）；
  3. 规则与文档批次（BR-071、grpc-external-api.md、新合同文档、README）；
  4. 证据批次（Gate C：live 探针 + 证据文档 + 覆盖索引同步）；
  5. 部署批次（Gate D：rebuild + cutover + bundle 重生成 + Mac 重钉）。
- 与其它设计的关系：news-coverage（D6 已答）/ admission-index（无 provider 行）/ overseas、trading-calendar 无耦合。

## 8. 拍板与实施记录（待填）

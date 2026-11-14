# RealtimeQuotes 缺价错误按 Provider 归属 Gate A 设计

状态：已拍板（D1=方案 A，2026-11-01）；Gate B/C 已实施（2026-11-14），待部署（Gate D，未授权）  
问题 op：无；修改现有 `ErrorDetail` / `ProviderAttemptDetail` 错误合同  
适用操作：`RealtimeQuotes`

## 1. 问题与依据

多 Provider 路由中，不同数据源可能对“哪些股票缺最新价”给出不同答案。当前合同把缺价代码集中到 `ErrorDetail.instruments`，既无法表达“哪一家缺了哪些”，又与实际实现和规则冲突。

用户已明确目标：**谁缺报谁**。每个 Provider 只报告自己缺价的代码；不合并、不相互代表、不把最后一个 Provider 的名单当作全部。

当前材料存在三处断裂：

1. `market.proto:174-198` 只有 `ErrorDetail.instruments = 12`，`ProviderAttemptDetail` 没有名单字段。
2. `docs/business_rules.md:1456-1468` 的 BR-074 规定顶层字段只承载“最终失败臂”名单；`docs/integrations/grpc-external-api.md:1131-1133` 跟随该语义。但这仍会丢失前面 Provider 各自缺了哪些代码。
3. `crates/magic-market-service/src/lib.rs:742` 会把缺价转换为 `rejected / no_last_traded_price`，同文件 `:925-958` 的 rejected 闭合表却没有这个 reason，导致合法 attempt 被判为内部合同错误。审计本地反例稳定得到 `Internal("provider attempt state is outside the closed contract")`（`target/audit-20261029-deep/REPORT.md:66-84`）。

这不是增加新数据能力，而是修正现有错误合同与实现。无需新增 op、Provider、准入行或 HTTP 依赖。

## 2. 现状核实

| 层 | 当前事实 | 缺口 |
|---|---|---|
| proto | `ErrorDetail.instruments` 字段 12；`ProviderAttemptDetail` 字段 1-6（`market.proto:174-198`） | attempt 无自己的名单 |
| service 路由 | `no_price_lists` 平行数组保存各臂名单，失败时挑一个写入 route 顶层（`lib.rs:476-588`） | 无法按臂传给客户端 |
| attempt 转换 | 缺价 reason 已生成（`lib.rs:742`），但闭合允许表漏项（`lib.rs:925-958`） | 合法缺价 attempt 变 Internal |
| service 错误类型 | `ProviderAttempt` 只有 provider/outcome/reason/retryable/terminal（`lib.rs:846-853`） | attempt 不携带名单 |
| gRPC 映射 | attempt 只映射五个基础字段（`app.rs:1286-1298`）；顶层 instruments 从整份错误复制（`app.rs:956-959`） | wire 无法表达谁缺报谁 |
| 规则/文档 | BR-074 与公开示例规定最终臂顶层字段（`business_rules.md:1456-1468`、`grpc-external-api.md:1117-1133`） | 与“谁缺报谁”冲突 |

事实状态：

- **已核实**：上述源码、proto 和规则行号来自当前工作树；工作树源码 diff 为空。
- **已实测**：审计反例稳定触发 attempt 闭合 Internal；部署侧曾观察到一次未钉源 `000016` 请求 gRPC 13、同一请求下一次 gRPC 0，说明失败具有完成顺序依赖。
- **未验证**：本次修改后的 Mac 读取行为；修改后的真实 wire trailer 大小；线上缺价是否每次都能稳定复现。

## 3. 拟议变更

### 3.1 对外语义

1. **单 Provider 缺价**：继续使用 `ErrorDetail.instruments`（字段 12），reason 为 `no_last_traded_price`，内容为该 Provider 的缺价代码。现有行为不变。
2. **多 Provider 路由失败**：`provider_attempts` 的每个 `ProviderAttemptDetail` 携带自己的 `instruments`。谁是 `no_last_traded_price`，名单就属于谁；其它 attempt 的名单为空。
3. **不合并**：不同 attempt 的名单不去重合并，不互相覆盖，也不把首臂或最终臂复制给其它 attempt。
4. **顶层为空**：多 Provider 路由的 `ErrorDetail.instruments` 固定为空。顶层 reason 仍为 `provider_route_exhausted` 或 `provider_route_stopped`。
5. **顺序与边界**：名单按请求顺序去重、不带交易所后缀；每份名单最多覆盖请求的 1..=60 个唯一代码，禁止截断。attempt 仍遵守最多 16 项、序号从 1 连续。

### 3.2 proto 变更

在现有消息末尾新增字段，不改字段编号和已有类型：

```proto
message ProviderAttemptDetail {
  uint32 ordinal = 1;
  string provider = 2;
  string outcome = 3;
  string reason_code = 4;
  bool retryable = 5;
  bool terminal = 6;
  // Request-order codes this attempt reported as lacking a last-traded price.
  // Non-empty only when reason_code = no_last_traded_price.
  repeated string instruments = 7;
}
```

`ErrorDetail.instruments = 12` 保留，注释改为“单 Provider 缺价的名单；多 Provider 路由为空”。

### 3.3 内部实现边界

- `ProviderAttempt` 增加自己的名单，在现有 `provider_attempt_from_error` 边界一次写入；其它内部层不再重新判断 reason 或重建名单。
- 删除 `ProviderRouteFailure.instruments` 顶层字段和 `no_price_lists` 平行数组，避免同一事实存在两个来源。
- app 只做字段映射：attempt.instruments → wire attempt.instruments；route 顶层为空。app 不增加二次校验、不增加防御分支。
- 不新增 helper、错误包装类型、重试层或 try/catch。

### 3.4 示例

Sina 缺 `600519`，Tencent 缺 `000016`，两者都失败：

```json
{
  "reason_code": "provider_route_exhausted",
  "instruments": [],
  "provider_attempts": [
    {"ordinal": 1, "provider": "Sina", "outcome": "rejected", "reason_code": "no_last_traded_price", "retryable": false, "terminal": false, "instruments": ["600519"]},
    {"ordinal": 2, "provider": "Tencent", "outcome": "rejected", "reason_code": "no_last_traded_price", "retryable": false, "terminal": false, "instruments": ["000016"]}
  ]
}
```

Sina 缺 `600519`，Tencent 超时：Sina attempt 携带 `["600519"]`，Tencent attempt 为空，顶层为空。

## 4. 影响面与风险

| 项 | 影响 | 处理 |
|---|---|---|
| proto descriptor | 新增字段 7，`contract_sha256` 改变 | 生成新 descriptor，交付新 client bundle |
| Mac 客户端 | 旧逻辑只读顶层 `ErrorDetail.instruments`，route 场景将不再拿到该字段 | 改为读取 `provider_attempts[i].instruments`；联调正负例作为部署门槛 |
| 单 Provider 调用方 | 顶层字段不变 | 保持现有解析 |
| service | 错误类型、route 收尾和测试 fixture 改变 | Gate B 最小实现，TDD 反例驱动 |
| 规则/文档 | BR-065 的 rejected 集合需加入 `no_last_traded_price`；BR-074 需改为按 attempt 归属；公开示例更新 | 同批修改并加合同测试 |
| 安全 | 名单只含请求代码，不含上游文本、URL、凭据或响应体 | 继续使用现有严格错误边界 |
| 体积 | 最坏 16 个 attempt × 60 个代码，大于原单一列表 | 保持有界、禁止截断；Gate C 检查真实 wire 大小 |
| 发布 | 二进制和合同都变化 | 生成新 bundle，部署后验证身份与错误样例 |

不新增 op、Provider admission、HTTP/TLS 依赖或异步路径。

## 5. 决策点

### D1 缺价名单归属 — 已答（2026-11-01）

| 方案 | 行为 | 结论 |
|---|---|---|
| A | 每个 attempt 携带自己的缺价名单；route 顶层为空 | **采用** |
| B | route 顶层只放最终 attempt 名单 | 否决；丢失前面 Provider 的归属 |
| C | route 顶层放各臂合并去重名单 | 否决；无 Provider 归属，调用方无法判断谁缺 |

用户原话：“应该是 谁缺报谁吧”。因此 D1=方案 A，不再要求二次选择。

## 6. 未验证项

- 新 proto 字段在 Mac 客户端实际反序列化和重试逻辑中的行为尚未联调。
- 修改后的 `magic-error-detail-bin` 在真实路由最坏情况下的 trailer 大小尚未测量。
- 线上 `000016` 失败具有完成顺序依赖，不能把单次成功或失败当作最终验收；Gate C 以本地确定性反例为主、部署后有界探针为辅。
- 缺少独立数据源确认某些代码是否全局无最新价；本设计只承诺按 Provider 报告它自己的判断，不承诺跨源真相。

## 7. 价值评估与拆分

修复后：

- 已复现的 `no_last_traded_price → Internal` 可以恢复为合法 attempt；较慢成功臂不再被快速缺价臂提前截断。
- Mac 能看到每个 Provider 各自缺了哪些代码，可分别决定剔除或重试，而不是解析文本或猜测最终臂。
- BR、proto、service、gRPC 和测试使用同一个归属规则，减少跨机器合同漂移。
- 恢复 all-targets 编译和依赖安全门禁；这些是交付能力提升，不是行情准确性提升。

不承诺性能百分比、跨源缺价真相或“所有实时报价失败消失”。

实施拆分为：

1. 加入 attempt 闭合允许项，消除已复现 Internal；
2. attempt 携带名单并完成 gRPC 映射；
3. 同步 BR/proto/公开文档和回归测试；
4. 修复 example 编译与依赖门禁；
5. 完整门禁、构建、bundle 和部署验收。

forming daily bar、blocking cancellation 和 I2/I6 边界不在本设计内。

## 8. 拍板与实施记录

- 2026-11-01：用户确认“谁缺报谁”；D1=方案 A。
- 约束：不合并名单、不用最终臂代表全部、不在 app 重复校验；单 Provider 顶层字段保持。
- 2026-11-14：Gate B/C 实施完成（service 闭合表 + 每 attempt 名单、proto 字段 7、app 一对一映射、BR-074 与外部文档、示例 fixture），descriptor `3ee2cd2df741c1a19ce3dadf86f851a3b766016bf2f8f0ecf4d421afb00548f3`；未部署。提交：8005384（service）、4847a3b（grpc/wire/规则）、7140498（example）、4465c32（依赖）；Gate C 证据见 `docs/evidence/2026-10-29-realtime-no-price-route-remediation/README.md`。
- 后续：部署需 Gate D 授权，并生成新 bundle、完成 Mac 正负例联调后才进入切换。

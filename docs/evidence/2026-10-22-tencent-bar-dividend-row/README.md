# Tencent 日线除权行（第 7 元素）导致整只票解析失败（2026-10-22）

## 现象

Mac 侧 `HistoricalBars` 全量拉取约 1/4 标的失败、需逐只重试（其 handoff
`handoff-windows-externalv1-20261022.md` 第 5 项）。服务端只报
`FAILED_PRECONDITION`：`day bar row has 7 fields; expected 6`。

## 根因

Tencent `fqkline` 的 `day` 行（未复权请求：`param=<symbol>,day,,,<n>,none`）在除权日
会多出第 7 个元素，内容是分红/除权对象，不是 OHLC 字段：

    ["2026-09-24","11.350","11.300","11.470","11.290","1043819.000",
     {"nd":"2026","fh_sh":"2.49","djr":"2026-09-23","cqr":"2026-09-24","FHcontent":"10派2.49元"}]

`crates/magic-tencent-rs/src/bars.rs` 的 `parse_bars_response` 对非日内行硬要求
6 个元素，遇到该对象即整只票报错（fail-closed 逐票失败，不是整批）。窗口内每出现
一个除权日就会触发一次，所以失败率随窗口长度和分红季变化——与 provider 数据缺口无关。

样本（真实 payload，未脱敏；`tencent_day_rows_with_dividend_object.json`）：
`sz000001` 2026-09-24、`sz000063` 2026-07-29、`sh601398` 2026-10-21`。

## 实测（线上 10.211.55.3:50051，2026-10-22 15:54 +08:00）

同批 20 只、`interval=Day`、`limit=60`（不传起止日期）：

| 结果 | 数量 | 标的 |
|---|---|---|
| 成功（`records=60 complete=1`） | 11 | 600519 000002 000100 300059 600030 600036 600887 601012 688111 000858 002304 |
| 失败（`grpc_status=9`，`day bar row has 7 fields; expected 6`） | 9 | 000001 000063 002415 002594 300750 601318 601398 601857 603259 |

原始输出：`probe_before_limit60_20instruments.txt`（9/20 = 45%；Mac 侧约 1/4 属于
同一原因，比例差异来自窗口与标的选择）。

同族影响：`TechnicalBars`（2026-10-21 起走同一条 Tencent `fqkline` 家族）共用该解码器，
同样会在除权日整只失败。

## 另一条独立失败面

带 `start`/`end` 的 `HistoricalBars` 请求在当前 Tencent 臂被整体拒绝：
`UNIMPLEMENTED: Tencent bars do not expose a verified normalized date-range selector`
（只接受"省略日期 + limit"的尾部 N 根）。调用方若按 Hithink 的显式区间形状发请求，
失败率是 100%，与本条解码缺陷无关。

## 修复

`crates/magic-tencent-rs/src/bars.rs`：

- 新增 `carries_dividend_annotation(fields, expected, intraday)`：仅当非日内、字段数
  为 `expected + 1`、且第 7 个元素是 JSON 对象时放行；其余多字段形状仍报
  `Protocol`。
- 六列语义不变（未复权价、量），分红对象不进记录（`Bar` 无对应字段），因此
  合同与 `record` schema 均未变。
- 回归测试 3 条：接受带分红对象的日线行并校验 close；拒绝非对象的第 7 字段；
  拒绝日内行的第 7 元素。`cargo test -p magic-tencent-rs` 31 passed，
  `cargo fmt --check` / `cargo clippy -p magic-tencent-rs --all-targets` 干净。

## 部署与复测（2026-10-22 16:55 +08:00）

部署 `f4e5e6e`（stop → `bin` ↔ `bin.backup-60b39a76` → start），listener PID 105444：

| identity 字段 | 值 |
|---|---|
| service_version | `0.2.0` |
| source_revision | `f4e5e6e7de3a8254c433588c18235844d15fc4d8` |
| contract_sha256 | `dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（未变） |
| binary_sha256 | `b131ff5866a7b1d3de30df5fa1139cd7e59b8cbf7d73f6b49ee3d27944a25c65` |

同批 20 只、`limit=60` 复测（`probe_after_deploy_limit60_20instruments.txt`）：**20/20 成功**，
每只 `records=60 complete=1 provider=Tencent`，含部署前失败的全部 9 只。

附带提交 `f514634`（fix(test)）：`63d488c` 新增的 `TdxError/TencentError::NoLastTradedPrice`
未在 router 的 caller-owned 分类器中覆盖，工作区测试编译失败（4×E0004）；补为
`FailureKind::NoData`。

## 状态

源码已修改并自测通过，尚未部署（Gate D 未执行）。部署后应复测同一批 20 只，
预期 20/20 成功、`complete=1`。

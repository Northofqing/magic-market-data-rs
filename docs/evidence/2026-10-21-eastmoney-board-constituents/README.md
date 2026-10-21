# 东财板块成分股（BoardConstituents / Eastmoney）准入证据（2026-10-21）

## 目的

Mac 侧需要「按东财板块代码取成分股」：`BK1512` → 成分股代码列表，provider 必须是
`Eastmoney`。此前 `BoardConstituents` 只有 TDX 臂（`tdx:<category>:<name>`），
BK 码会被拒。本次新增 Eastmoney 臂，合同不变（op 28 / 同一 request 与 record schema）。

设计与边界：`docs/integrations/2026-10-21-eastmoney-board-constituents-gate-a-design.md`；
provider 页：`docs/integrations/eastmoney-board-constituents.md`。

## 实现位置

- `crates/magic-eastmoney-rs/src/board_constituents.rs` —— 解析、分页、完整性、错误映射。
- `crates/magic-eastmoney-rs/examples/board_constituents_probe.rs` —— 本地 live 探针。
- `crates/magic-market-composition/src/grpc_production.rs` —— 注册 Eastmoney 臂（op 28）。
- `crates/magic-market-grpc-server/src/app.rs` —— 显式 `preferred_provider=Eastmoney`
  的 BoardConstituents 不再占用 TDX 专用池。

## 本地探针（Windows 直连东财，2026-10-21 15:5x +08:00）

| 文件 | 命令 | 结果 |
|---|---|---|
| `probe_bk1512_run1.txt` | `... -- BK1512 100` | `records=11 complete=true issues=[]`，1038 ms |
| `probe_bk1512_run2.txt` | 同上（独立第二次） | `records=11 complete=true issues=[]`，1041 ms |
| `serial_bk0425_1..3.txt` | `... -- BK0425 68` 串行 ×3 | `records=68 complete=true`，1211 / 1037 / 1036 ms |
| `probe_bk0500_300.txt` | `... -- BK0500 300` | `records=300 complete=true`，3051 ms（3 页） |
| `probe_bk0500_limit5.txt` | `... -- BK0500 5` | `records=5 complete=true`（源顺序前缀） |
| `negative_bk9999.txt` | `... -- BK9999 10` | `InvalidRequest("unknown Eastmoney board code BK9999 (rc=100)")` |
| `negative_tdx_code.txt` | `... -- "tdx:industry:融资融券" 10` | `InvalidRequest(... BK#### ...)` |

`BK1512`（生猪养殖，11 只）返回：
`002714 300498 002157 600975 000735 603477 002124 001201 605296 000048 002100`。

## 完整性规则

`pz=100` 分页；页间 `total` 必须恒定；收集 `min(total, limit)`；短读、跨页重复、
`total` 漂移、`rc=0 && data=null` 都是整单失败（`Protocol`）。
`rc=100/102 && data=null`（码不存在）是 `InvalidRequest`。

## 准入

`BOARD_CONSTITUENTS_EASTMONEY_ADMITTED=true`（2 次独立 live + 3 次串行）；
台账行在 `docs/integrations/admissions.tsv`。

## 生产验证（2026-10-21 16:2x +08:00）

部署 `d75f09d`（含 `77ca0bf` 特性与默认路由钉定），GetHealth 四字段：
`0.2.0` / `d75f09de9e407e68140346bb1c7de788c2e5b604` /
`dde8897c4559b7a057bd33a26f8fd1d85aef5c3dcfb86195be10115e6af27688`（不变）/
`0ee33203fa477a0bedf6cac91d807db3d97e4aaa34aee01067ee63c6a4459ce2`；
listener PID 48948，回滚目录 `bin.backup-8d3ad640`。

线上 mTLS 探针：

| 请求 | 结果 |
|---|---|
| `BoardConstituents {"board_code":"BK1512","limit":11}` + `preferred_provider=Eastmoney` | `records=11 complete=1 provider=Eastmoney`，`board_name=生猪养殖`，`source_at=null`，`batch=eastmoney-web:board-constituents:unix-ms:…` |
| `BoardConstituents {"board_code":"tdx:industry:融资融券","limit":3}`（不传 provider） | `selected_provider=Tdx`、`records=3 complete=1`（默认路由未变） |
| `BoardConstituents {"board_code":"BK9999","limit":3}` + Eastmoney | `grpc_status=3`、`unknown Eastmoney board code BK9999 (rc=100)` |

# G2 · 受控单次执行与离线验收

G2 延续 [G1 原生基线](../README.md#native)，不提供交互式模型、任意命令、发布权限或独立证据签发器。下列均为**隔离测试**；镜像与源码由管理员在仓库外核准，本目录的 [editor](editor) 仅为无工具合成回复，绝不能登记为真实推理。没有 `toolchain.processors` 的旧工作单、签名和 Node 入口不变。

## 登记与运行

1. 从可信源取固定的 Linux amd64 工具链、离线依赖和完整镜像 ID。先按 [processor.rs](../../../crates/engine/src/project/processor.rs) 的 `ProcessorRef::bind` 构造 model、self_test、verify、build 四种角色。摘要覆盖角色、版本化配方、固定参数、准备动作、测试入口、环境和镜像。不得使用标签、自由参数、待测仓库提供的启动器或凭据。`structured-json-v2` 只执行受信镜像 `/opt/clade/editor`，无源码挂载；接收一个 `turn/start`，只返回有序完整文件 JSON 和被批准的测试 ID。
2. 在原受信 Registry 的 Toolchain 内固定 `processors={schema:2,model,test,verify,build,compile,required_code,limits}`，`tools` 为四个组件升序集合，`image_digest` 为自测镜像。Profile 引用同一套件，读写规则只可缩小。Candidate 和已启用的 Pr 绑定 verify，Build 绑定 build；`fixed_v2` 参数为空。必需检查绑定 test 组件、相同阶段、超时和预期退出 0；批准页面列出模型读集与编译输入。可复用[完整构造样例](../../../tests/support/work/processors.rs)，不可复用其中的身份、测试授权或历史证据。
3. G1 `pin` 的 `compile` 须与登记清单相等。清单含所有锁、编译资源和写槽，路径排序唯一；读规则独立选择。设备从签定 B 提取 C 的原始 Git 字节，重验 B、完整树、锁和 C 的清单摘要，不把 C−R 交给模型。`required_code` 为已批准文件中的 UTF-8 半开字节区间，最多 32 片、每片 1–4096 字节。其余源码只发授权引用；同文件按递增绝对范围读取，可以跳过中间字节，不允许倒退。只有已上传且能完整核对的终版草稿可按 `draft_ref` 取片；没有第二次编辑入口。
4. 复用 G1 的非模拟数据库、试验来源和审批流程。按 [cap.json](cap.json) 形状登记设备，设置原设备配置及 `CLADE_MODEL_IMAGE`、`CLADE_TEST_IMAGE`（去前缀的完整 ID），`CLADE_PROCESSORS_DIGEST` 为本单冻结的 `processors_digest`，核对管理员版本后执行 `clade-agentd processed-once <能力文件>`。可选 `CLADE_SOURCE_REQUESTS` 只接受有界 JSON 数组，例如 `[{"index":0,"offset":0,"limit":96}]`；index 指已签 optional 列表，未指定则不选读。不得将这些设置传给模型或被测进程。
5. `limits` 显式登记总窗口 `window`（≤65,536）、单轮输出保留 `output`、累计输出 `total_output`、动作 `actions`、调用 `tests`、`fee_micros=0`、`step_ms`（7,000–20,000）及原始输出上限 `log_bytes`（≤524,288）。按 bytes/v1 再扣 1,024 固定余量；正文、输入、读取、检索、轮次及总时限另受原授权限制。每轮预占整个输出上界，不靠重试或接管刷新。超量、未知能力、镜像不符或锁漂移即停。

**执行与诊断**：`test.request → test.running → test.observed`，取消、暂停、显式接管、失败和到期重领记录中断。只有同版净改动、输入摘要及正常自测终态可上传；重建时复算整条调用链。自测是 advisory。普通池进程使用只读根、无网络、UID/GID 1000、1 CPU、768 MiB、96 进程；只有编译容器使用 64 MiB 可执行、nosuid/nodev 临时盘。编译工具通过 `/usr/bin/env -i` 的受控环境直接执行。数据库不保存设备原文日志；日志位于仅受信服务可访问的独立目录 `test-<log_ref>.log`，不得挂载给候选。可读日志首行为受控 JSON 头，随后是按长度分隔的原始输出。进程启动失败、取消或超时可能无可用输出。对模型不返回原始输出；只保留固定诊断类别和截断状态。没有受信信号证据时不将 Docker 客户端信号或退出 137 推断为访客信号，内存上限由 cgroup OOM 记录判定。管理员负责按保留期、证据引用和未决状态清理日志，活动调用和未对账记录不得回收。

**独立验证**：沿用 .6 的实际授权/先记意图门；核对原始 H、冻结材料、签发者与 `verification_grant`，在受信验证服务中调用 [IndependentCheck](../../../crates/runner/src/candidate/processor.rs)。服务按固定的共享 `VerifierLedger` 原子占用 invocation，根目录在所有作业 scratch 之外，按授权回调重查撤销和时限。不得由请求指定存储根、密钥、授权结论或执行参数。验证票用原调用角色密钥认证，非证据签发密钥；G2 的受信回执还需 MAC 覆盖 `observation` 和 `processor_log_hex`，并以同一 log_ref 和 SHA-256 绑定 EvidenceSet 对应项。旧式绿灯、设备自测或无原始事实不能作为新版证明。上线服务、构建签发和交付消费不属于本阶段。

## 非特权复验

以下命令仅在专用本机测试环境运行，无需特权 DinD。不得挂载宿主 Docker 控制套接字，不使用远程 Engine 或真实模型。以下占位符需替换为已核准的本地完整镜像 ID。各行串行运行并检查退出码。

```powershell
$env:CARGO_NET_OFFLINE='true'
$env:CLADE_DOCKER_ENDPOINT='npipe:////./pipe/kiri'
$env:CLADE_GO_IMAGE='<64位Go镜像摘要>'
$env:CLADE_TS_IMAGE='<64位TypeScript镜像摘要>'
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -GoImage "sha256:$env:CLADE_GO_IMAGE"
cargo test --locked --offline -p clade-runner --features processor-lab --lib -- candidate::processor::tests::cargo_exit candidate::processor::tests::isolated_compiler --ignored --test-threads=1 --nocapture
# 按下节准备完整离线 Rust 工具链，缺失时停止。
$env:CLADE_RUST_IMAGE='<64位Rust镜像摘要>'
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -RustImage "sha256:$env:CLADE_RUST_IMAGE"
$env:CLADE_RUST_POOL_IMAGE=$env:CLADE_RUST_IMAGE
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -RustImage "sha256:$env:CLADE_RUST_IMAGE" -CladeCheckout
cargo test --locked --offline -p clade-runner --features processor-lab --lib -- candidate::processor::tests::isolated_rust_checkout --exact --ignored --nocapture
cargo test --locked --offline -p clade-runner --features processor-lab --lib -- container::tests::compiler_stops_after_lost_lease --exact --ignored --nocapture
```

- 普通 `-M3` 只加 Clade 基线预检，不启动目标开发。`-GoImage` 和 `-RustImage` 互斥，各自从小型目录检索项目登记、签发、受控编辑开始，覆盖编译失败、测试失败和通过、独立从 H 验证及错票/重复请求。须同时命中对应语言封存、独立验证与单测通过标记。`processor-lab` 仅控制显式集成测试，不影响原 M4 的 ignored 套件。两个 101 的宿主探针只执行受控常量合成样本，不接受用户输入，不计隔离 Rust 通过。
- TypeScript 自测和复核先执行 `tsc --noEmit`，只在成功且未截断后执行固定测试。宿主在日志头另记 `typecheck_exit`，通过证明须能重验两次成功。测试输出不能重定性编译结果。测试返回 125–127 与 Docker 启动错误重叠，保留原码并归入 `unknown`。
- 受信基础镜像需具备 `/bin/sleep`、`/usr/bin/env`、`/bin/cat`、cgroup v2 和 UID 1000 可读的离线工具。Go 入口 `/opt/go/bin/go`，在只读 `/opt/cache` 预热锁定版本的标准库，运行中只在 `/tmp/cache` 建独立副本；禁自动工具链和联网。TS 固定 `/opt/typescript/lib/tsc.js`、`tsconfig.json`、`package.json`、`package-lock.json` 和受限测试入口 `test.cjs`，不执行包管理脚本。建议在仓外独立目录按 [Go 构建定义](go.Dockerfile) 和 [TS 构建定义](ts.Dockerfile) 以 `--network=none --pull=false` 离线准备，目录中只放已审工具与许可文件，不要复制用户配置。
- RustWorkspace 运行小型离线项目，RustCli 保留普通池限额。真实 Clade CLI 使用单独登记的 RustCliPool。模型没有工作树挂载，编译器看不到 Git 元数据或凭据。缺镜像或容量不足时停止。

## Rust 离线镜像

本目录的[准备脚本](prepare-rust.cjs)和[镜像定义](rust.Dockerfile)固定 Linux amd64、Rust 1.91.1、Cargo 1.91.1 与 Debian 12 系统编译器。脚本依赖 Node 22+、Git、tar 和仅下载阶段需要的 curl。在仓库外使用全新专用目录，在仓库根运行。仅允许管理员在单独获准的准备阶段匿名拉取官方镜像或缺失的公开 crate。不得将源码、宿主 Cargo 配置或 target 放入构建上下文。

```powershell
$dir=Join-Path $env:TEMP ('clade-rust-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir,"$dir\anon" | Out-Null
$base='docker.io/library/rust@sha256:8514999d4786ef12efe89239e86b3d0a021b94b9d35108c8efe6c79ca7dc1a65'
$hostPipe='npipe:////./pipe/kiri'
# 只在首次准备阶段运行。离线复用时改为复制已核验的 base.tar 到 $dir。
docker --config "$dir\anon" --host $hostPipe pull --platform linux/amd64 $base
if ($LASTEXITCODE) {throw 'pull'}
$id=docker --config "$dir\anon" --host $hostPipe image inspect --format '{{.Id}}' $base
if ($id -cne 'sha256:1a3ca9cb5668e73d5b66e69e8c87403173dfa5c4e689189714b801b0fb8c59a2') {throw 'base'}
docker --config "$dir\anon" --host $hostPipe image save -o "$dir\base.tar" $id
if ($LASTEXITCODE) {throw 'save'}
node fixtures/m5-5/processors/prepare-rust.cjs --fetch $dir
# 已有归档缓存时，以上拉取、保存和 --fetch 改用复制归档及以下命令
# node fixtures/m5-5/processors/prepare-rust.cjs --offline $dir "$cache\crates"
if ($LASTEXITCODE) {throw 'offline inputs'}
docker --context kiri build --network=none --pull=false --platform linux/amd64 --load -t clade-g2-rust:1.91.1-pool-v2-8acf495b "$dir\rust-build"
if ($LASTEXITCODE) {throw 'build'}
docker --context kiri image inspect --format '{{.Id}}' clade-g2-rust:1.91.1-pool-v2-8acf495b
```

脚本核对 `cc824f5` 的 Cargo.lock 与工作区锁中的外部名称、版本、来源及校验和，任何差异停止。只接收这两份锁共同核准的 334 个 crates.io 包，逐包校验、展开并写目录源校验表。核对基础镜像的两个指定层 SHA-256 后使用离线 ADD，避免构建器解析在线标签。镜像内 `/opt/locks.json` 记录两份锁及清单摘要，`/opt/dependencies.sha256` 记录包名和 SHA-256。保存独立的 base.tar、crates 及镜像，删除可再生的 rust-build。重建时核对版本、层和清单，再登记实得的完整镜像 ID。不得仅凭标签或一次构建的 ID 授权新镜像。

## 专用池与工作单

- 这里的 RustCliPool 是独立的固定配方。受信管理员在执行器和验证器分别设置 `CLADE_RUST_POOL_IMAGE`，值为精确的 64 位镜像摘要。注册、派发与本地三处必须匹配。普通池、模型与旧协议均不获得该额度。测试上限 90 秒，含准备与清理，编译命令预留末尾 6 秒。2 CPU、4,096 MiB、96 进程、2,048 MiB 独立 tmpfs，只在编译盘允许执行，禁 suid 和设备节点。每份工作单还受原批准总截止和 90 秒无进展上限约束。演练总预算 360 秒，输入窗口 39,936 字节，输出预占 24,576 字节，日志上限 524,288 字节。模型仍按 18 秒一步运行。
- [guard](guard.c) 以 UID 1001 充当容器 PID 1，编译与测试为 UID 1000。每 6 秒重查同代租约或验证授权，按剩余时间缩短续期，最长 14 秒，另有不可延长的单调时钟上限。失联时容器自动退出，宿主按不可变 ID 清理。日志头记录 cgroup v2 内存及进程数峰值、CPU 累计微秒、临时盘结束字节及每 3 秒采样并纳入终值的最大值。采样间隔内的瞬时峰值可能更高。
- `-CladeCheckout` 只用既有提交 `cc824f5` 的原生 Git 对象登记完整 B，授权编译 93 项，按需读取并修改两份 CLI 文件。新增行为只在临时候选中存在。合成模型按协议单次回复，检查不计真实模型、L1/L2 或下一阶段的多轮自举。设备目录清除后物化 H。独立验证使用单次派发、只读 H、单独的账本和冷临时盘。仅在回环环境用合成复核和签发身份，拒绝缺日志与冒充复核的自测，使用原意图查证后重验归档。
- 打开 `-Offline` 后，历史 P2/P3+ 需预装 Lance，P4 需预装执行器。脚本只查看这些本地镜像，Compose 禁拉取。所有 PostgreSQL 套件共享集成二进制目录，请串行执行。

## B0 双引擎

仅适用于另获授权的专用 Kiri 试验。需预装离线 Docker 27 DinD、两种 Node 22 基础镜像、执行器、PostgreSQL 和宿主 Rust musl 目标。按 [M4 交接说明](../../m4/README.md#handoff)准备对端。启用特权前以 `docker --context kiri build --network=none --pull=false --load` 分别从 `infra/peer`、`fixtures/m5-5/editor`、`fixtures/m5-5/processors` 构建带本轮专属标签的镜像，核对三个完整 ID。以下变量均使用含 `sha256:` 的本地 ID。

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M4 -Handoff -PeerDocker `
  -PeerImage $peerId -EditorImage $legacyEditorId `
  -ProcessorEditorImage $processorEditorId -ProcessorRustImage $rustId
```

仅临时 DinD 守护容器使用特权，网络为 none，仅挂本项目数据卷。禁止挂载宿主控制套接字。两个处理器参数必须同时给出，缺少时旧交接不计 G2。G2 使用固定 [Rust 目录样例](catalog.json)，不向对端复制 Clade 真实仓库。核对不同 Engine 身份、两代现场容器、累计预算、首代观察中断、真实到期、拒绝迟到请求、重放封存 ACK、唯一候选与双端离线重建。脚本回收本次随机项目，另核对 `docker --context kiri ps -a`、网络、卷、镜像标签和保留的临时目录。只按本次确认的名称和 ID 回收，不能全局清理。异常时先核实现场、留存证据，再按原意图查证。

# M4 · 设备与隔离执行

[运行入口](../../README.md) · [审批前置](../m3/README.md) · [协议类型](../../crates/engine/src/device.rs) · [验收](../../tests/postgres_m4.rs)

## 复验

```powershell
npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund
powershell -NoProfile -File tests\postgres\check.ps1 -M4
```

Windows PowerShell、Rust 2024、Git、Chrome、Node 和本机 Docker Compose/Buildx。脚本在独立临时集群运行，用临时 Git 仓库和虚拟认证器完成真实浏览器审批。两个不同主机名、独立令牌的 Linux 客户容器各自构造 HTTP 请求，经标准输入输出隧道和宿主机屏障并发认领。实际的 `clade-agentd` 进程分别执行 Prettier 和 Codex。测试模型仅返回固定的合成事件流；不会调用云端、访问用户 Codex 配置或证明模型能写出正确代码。`execution-test` 配置只供测试，切勿在真实工作流中将其作为模型服务。

<a id="handoff"></a>

## 双机交接验收

先按上节安装浏览器测试依赖。以下三种模式都会先运行 `-M4` 原套件，再在独立 `handoff` 工作区通过 Chrome 完成新的审批。测试会在各自临时目录内生成固定内容的两次 Git 提交和独立克隆，不改 Clade 工作树。预留至少 30 秒等待真实租约到期。

```powershell
# 本机演练，两个独立进程和克隆，报告 local-rehearsal
powershell -NoProfile -File tests\postgres\check.ps1 -M4 -Handoff

# Kiri / Linux amd64 Docker：显式启用独立的 Docker Engine，报告 docker-peer
powershell -NoProfile -File tests\postgres\check.ps1 -M4 -Handoff -PeerDocker

# 仅当第二台受控物理主机已授权并完成下列准备。lab-b 是示例 SSH 别名。
powershell -NoProfile -File tests\postgres\check.ps1 -M4 -Handoff -Peer lab-b
```

**Docker 对端**：本阶段按用户接受的 Docker 双执行环境验收。需要可运行特权容器、支持私有 cgroup 命名空间的本地 Linux amd64 引擎，以及已安装 `x86_64-unknown-linux-musl` 目标的 Rust 工具链。用 `rustup target list --installed` 核对，缺失时由管理员先安装。首次构建需下载公开镜像和依赖，不使用模型账号、API key 或私有代码仓库。脚本仅在当前进程使用 `rust-lld` 交叉编译 Linux 设备和隔离测试二进制。

**v10 候选复验**：另需在获准准备环节从 `fixtures/m5-5/editor/Dockerfile`（上下文为其所在目录）构建并核验本地 `clade-editor:offline`，或传 `-EditorImage sha256:<64位小写十六进制>`。脚本向无网络对端流式导入该合成编辑器和 Node 自测镜像、核对不可变 ID。双端真实运行 `once` 并发认领，第一端封存前断开，第二端自然接管，迟到请求不得改变封存；两端独立 Git 快照与设备退出后服务端重建结果必须一致。勿把例行 M3 自动清理的临时标签作为持久来源。

<a id="native-handoff"></a>

**G1 · v12 原生候选交接**：有两条不同的验收入口。普通 `-M3` 保留单设备样例。以下命令只跑 G1 的两种原生对象格式，在**同一**本机引擎上运行两个独立 `native-once` 进程、仓库及中继；每组等待首个租约自然到期。使用已有测试依赖、PostgreSQL 和 Node 缓存，按 M3 流程在断网构建步骤中生成本次合成编辑器。不需要特权对端，不接受 `-ContextIndex` 或远端选择参数，不计双引擎通过。

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -M3 -NativeHandoff
```

只有另获本次专用环境的授权并完成下方离线准备，才可用上面的 `-M4 -Handoff -PeerDocker`。它在原 M4、只读上下文及 v2 候选复验之后，自动对 SHA-1 和 SHA-256 各跑一次 v3 原生交接。两个引擎必须有不同身份，Windows 与 Linux 对端分别用固定格式独立建树；无对端时不退回本机。成功须出现 `PASS: G1 verified docker-peer sha1` 和 `PASS: G1 verified docker-peer sha256`，且整条命令退出 0；`local-rehearsal` 字样只代表同引擎演练。两种方式均校验跨版拒绝、旧代迟到、封存前断线、封存入库后丢应答和唯一封存；移除两端目录后再核原生 H/T/D、真实 Git 补丁、独立试验检查和恢复。详见[交接断言](../../tests/browser/candidate-peer.cjs)、[登记与证据](../m5-5/README.md#native)。

**离线对端前置**：在独立获准的准备环节从 `infra/peer/Dockerfile` 准备并核验本地 `clade-m4-peer:offline`（也可用 `-PeerImage sha256:<64位小写十六进制>` 指定核定镜像），同时准备执行镜像、PostgreSQL、Node、musl 目标和 Cargo 缓存。特权复验期间不拉取、不构建镜像，任一缺失须停止。除原 T06/T07/T16 外，同一随机项目再用独立测试库和真实双端 `clade-agentd context` 运行新版读协议；先断开 Linux 端，等待数据库租约自然到期，再由 Windows 端接管。验证跨设备拒读、旧请求拒绝、共享预算和丢失结束应答后的单次生效。此项不是模型调用。

只有 `-PeerDocker` 会加载[额外 Compose 文件](../../infra/peer/compose.yaml)。[临时对端](../../infra/peer/Dockerfile) 使用特权模式运行内部 Docker daemon，**只能在可信专用测试环境使用**，不是针对恶意代码的安全边界。无宿主目录、控制套接字或端口映射，`network_mode: none`，内部 daemon 只监听 Unix 套接字。通过本机 Docker 管道复制测试所需文件和执行镜像，不复制整个工程或用户配置。[准备程序](../../tests/browser/docker-peer.cjs) 核对项目、服务、挂载和执行镜像，内部设备以 UID 1000 运行，能管理该临时引擎；其下的业务执行器不持有任何 Docker 套接字。

成功时应看到内层 `T07/T16` 通过、`distinct Docker Engines`、`mode` 为 `docker-peer`，以及 PostgreSQL 审计与重放断言通过。设备主机名、引擎 ID 和克隆路径仅比较摘要；相同引擎不能通过。Windows 与容器内 Linux 分别运行本机版和 musl 版 `clade-agentd`。各实例首次心跳按实例标签检查正在运行的执行镜像 ID 与导入时一致。协调机负责浏览器审批，两个设备经独立标准输入输出中继通信。不是两台物理机、两台独立虚拟机或公网传输测试。脚本退出时移除本次随机项目的对端、数据库、临时卷和专属对端镜像标签，保留共享执行镜像与构建缓存。失败不会改跑其他模式。`-PeerDocker` 与 `-Peer` 互斥。

**可选 SSH 对端准备**（仅在额外验证物理主机时，由管理员在第二台机器上操作）：

1. 使用相同版本、受信的 Clade 检出，准备 Git、Node 22 或更新版本、Rust 工具链及本地 Linux amd64 Docker。运行 `cargo build --locked -p clade-runner` 和 `docker build --load -t clade-executor:0.180.0 ./infra/runner`，确保当前账号可以使用本机 Docker、临时目录可绑定挂载，容器的非 root 用户可写测试副本。原生 Linux 请核对绑定文件的所有者与镜像用户 UID 1000 的兼容性。不要开放 Docker TCP 端口。
2. 在对端根目录设置 `CLADE_DOCKER_ENDPOINT` 为本地 Docker 管道或 Unix 套接字，执行 `cargo test --locked -p clade-runner --lib read_only_and_late_cleanup -- --ignored --nocapture`，保留 `1 passed` 的输出。协调机也会执行这项检查。它使只读审查与写进程同时存在，验证不能写文件、不能创建 `.git`，且旧容器清理后同一个写进程仍可继续。
3. 由管理员提供已核验主机密钥的专用 SSH 别名，保证非交互执行固定命令 `clade-m4-peer` 时只运行该检出中的 `node tests/browser/peer.cjs`，工作目录和脚本路径由对端固定，标准输出仅限协议。可在受控账号的命令目录配置入口，例如 `exec node /srv/clade/tests/browser/peer.cjs`。默认使用相对项目目录的 `target/debug/clade-agentd`（Windows 为 `.exe`）。无需向对端复制协调机配置、数据库凭据、浏览器登录或模型账号。
4. 确认别名对应**不同物理主机**，且双方均获授权处理合成测试资料。脚本不扫描或自动配置主机，不接受任意远程命令和参数。SSH 使用批处理和严格主机校验，不转发代理、X11 或端口；不可达、同名主机或副本提交不匹配均为失败，不改跑本机。主机名摘要是防误用检查，不是物理身份认证。

**证据**：[协调端](../../tests/browser/handoff.cjs) 在首轮两个拉取请求都就绪后才转发；[对端](../../tests/browser/peer.cjs) 运行真实 `clade-agentd once`，仅连接自己的回环中继。中继经标准输入输出传递合成的设备消息；协调端分别使用独立令牌，仅转发到临时服务的 `/device`。第一次交工与重试在入库前被中断，后续失败通知也被丢弃。测试读取 PostgreSQL 的时间与截止值等待自然过期，不修改交接任务时间。另一端重领并准备好工作树后，协调端暂缓转发新回执，先补送旧回执并重试旧认领。确认新租约仍有效、工作历史不变且运行仍在第二代后，才允许新回执入库。此故障注入针对设备请求传输，不是关机或中断整个 SSH 会话。

第二代交工首次入库后，协调端暂扣成功响应，等待设备实际超时并用原请求 ID 重试。成功需同时满足：脚本退出 0、对应的 `mode`、两代实例分别为 `expired` 和 `submitted`、旧回执报 `stale_attempt`、两边原始和格式化字节摘要匹配、审计先有一条拒绝再有一条成功、v2 重放的候选与第二代回执摘要一致。

跨物理机记录另需 `ssh-peer`、两端隔离测试输出和管理员确认的设备对应关系。只分享脱敏结果，不提供令牌、私钥或原始协议帧。任一端意外中断时，中继先关闭连接，给设备进程留出 35 秒回收容器；超时会报告实例和保留的现场。先确认执行实例已退出，再处理该次遗留的 `clade-handoff-*` 临时目录；不要批量清理其他测试实例。

## 从已批准运行开始

1. 使用独立 M3 正式配置的数据库，停写备份后 `clade migrate`。以 [M3 流程](../m3/README.md) 建立设计和计划。提案及启动时把示例 `b1`、`h1` 换成同一受信仓库的真实完整小写 Git 提交 OID，`base` 是 `head` 的祖先；把路径换成实际受约束的普通文本文件。示例中的短 ID 不可用于 M4。每次换目标都需要新卡和新审批。
2. 用 `clade serve` 启动协调器。管理员在相同配置下执行下列命令。`start` 中的 `executor` 是设备池名，示例是 `A`。`device-add` 仅在首次成功时返回设备令牌；只经安全渠道交付，不保存到仓库、日志或命令行。管理员凭据不交给设备。

```powershell
$cli = '.\target\debug\clade.exe'
$registration = (& $cli device-add laptop-a fixtures/m4/formatter.json | ConvertFrom-Json).result
$cap = [IO.File]::ReadAllText((Resolve-Path fixtures/m4/formatter.json).Path) | ConvertFrom-Json
$OutputEncoding = [Text.UTF8Encoding]::new($false)
@{request_id='queue-1';command=@{op='schedule';run='reviewed';capability=$cap;budget_seconds=300;attempts=3}} | ConvertTo-Json -Depth 5 -Compress | & $cli apply -
```

3. 在没有数据库、个人模型或发布凭据的设备进程中，预先设置 `CLADE_DEVICE_TOKEN`。将 `CLADE_DEVICE_REPO` 指向管理员核对过身份的、本地可信 Git 仓库，`CLADE_DEVICE_ROOT` 指向已创建、设备独占、仓库外的空目录。不得将任意第三方仓库配置、过滤器或不受信任的操作者放入宿主信任域。设备与协调器使用回环 HTTP，异机需另行配置受信加密端口转发，不能公开转发浏览器或设备接口。不要用不可信代理。设备 CLI 禁用 HTTP 重定向与自动代理。

```powershell
cargo build --workspace --locked
docker build --load -t clade-executor:0.180.0 ./infra/runner
$env:CLADE_DOCKER_ENDPOINT = docker context inspect --format '{{.Endpoints.docker.Host}}'
$env:CLADE_DEVICE_PORT = '7310'
.\target\debug\clade-agentd.exe once fixtures/m4/formatter.json
```

`watch` 每 5 秒拉取，设备忙、暂停导致的租约丢失和任务超时后继续；网络错误使用同一请求 ID 重试一次，连续错误最多再退避 5 轮。撤销或其他不可恢复错误退出。`once` 仅执行一次。检查 `idle`、`submitted`、`released` 和 `cleanup_error`；已确认的交工不会因回收失败重报为执行失败。

## 设备权限与预算

设备能力须与调度一致，包括仓库、设备池、`linux-amd64` 容器平台、工具、模型和 `edit` 或 `review`。每台设备同时最多一份有效租约。令牌只用于 `POST /device`，不是网页登录或管理员权限。设备属于受信代理，未实现硬件证明；仓库路径由管理员在本机显式配对。只接受已授权、尚未消费的执行意图；模拟安装无法加入正式设备。重复设备请求按工作区、设备和请求 ID 去重，冲突写审计。令牌只存摘要。

预算为每次调度总计 10–3600 秒、1–8 次尝试，包含排队和准备，不因接管重置。每个执行器容器 1 CPU、768 MiB、96 个进程；没有付费模型计费授权。每次认领租期 30 秒，约 6 秒心跳，90 秒无新进度视为停滞。心跳不是进展，同轮条目去重。超时后新设备轮询可重领；用尽预算不能重派。`execution` 的 `budget_exhausted`、`lease_live` 与 `binding` 分别表示预算、租约时钟和业务资格，不能单独代表放行。

以下每行是一份 JSON 输入。前两条交给 `query -`，后两条交给 `apply -`。设备列表每页 100 条，使用 `after` 续读。`control` 必须引用当前代次，`pause` 暂停，`resume` 恢复排队，`takeover` 放弃旧租约并重派，`cancel` 终止。另一个设备只能获得新实例、新目录、新代次。永久禁用设备会暂停未结束尝试。

```jsonl
{"op":"devices"}
{"op":"execution","run":"reviewed"}
{"request_id":"pause-1","command":{"op":"control","run":"reviewed","epoch":1,"action":"pause"}}
{"request_id":"disable-1","command":{"op":"disable_device","device":"laptop-a"}}
```

## 执行与恢复

- [Prettier](formatter.json) 3.6.2 用 `--no-config --no-editorconfig`，编辑执行 `--write`，审查执行 `--check`。只向非 root 容器挂载已核准的单个文件，路径为 `/work/target.扩展名`。仅支持 Git 模式 100644、非二进制 UTF-8、至多 1 MiB、1–16 个 ASCII 字母数字扩展名。不可访问 `.git`、Docker 套接字或宿主用户目录。工作树位于受控根目录下的实例 UUID 路径，使用 detached HEAD。只对本次已确认、干净、登记可核对的工作树执行普通 `git worktree remove`。有改动或异常的现场保留，确认归档和无活跃实例后由管理员处理。
- [Codex](reviewer.json) 使用 [镜像](../../infra/runner/Dockerfile) 内固定的 App Server 0.180.0。真实使用需由管理员提供**专用隔离的 Docker internal 网络**，通过 `CLADE_MODEL_NETWORK` 指定完整网络 ID；网络内仅授权的本地 Responses 服务以 `model:8080/v1` 提供相应模型。服务必须可信、不能向外转发。读取设计、计划和目标文件前需确保它们可在该信任域处理。容器内 `/state` 是一次性的，拒绝审批、工具提权和未知双向请求，不传用户全局账号。输出为公开报告，限制 4096 字节，不记录原始协议、内部推理或 stderr。不得在报告中放秘密。
- 通信失联时先核对原设备及实例。Codex 已取得轮次号、等待完成时 stdio 断开，只有当前租约仍有效、隔离实例还在、线程与轮次均吻合，才允许 `thread/resume`、`thread/read` 查询原结果。无法确认则暂停或等待失效，禁止盲发第二个 `turn/start`。进程或设备彻底消失时保留旧目录，新尝试从审批提交重建，不复用可写目录。正常停止只终止当前容器完整 ID；异常断电可能遗留容器和工作树，须核对 `clade.instance`、实际 HEAD 和状态后单独回收。
- 调度时从空的 v1 运行切换到 `clade.replay.v2`，加入续租和释放事件；旧日志不升级。交工结果仍是未验证候选，变更以 `candidate-` 加文件摘要表示，非 Git 提交或 CI 通过标记。不会启动合并或发布。
- 升级失败回滚；成功后需回退时先暂停设备、停止调度、保留变更和日志，将升级前备份恢复到独立数据库并重新核对在途任务，不直接降低版本号。不要复活备份中的设备令牌或租约。

`clade-runner` 复用 Tokio 管理子进程与超时；`ureq` 提供有界同步回环请求，避免手写 HTTP，放在阻塞线程。`tempfile` 仅测试使用。升级 SDK、镜像或 Git 版本须重验协议、挂载权限、保留与清理路径。跨物理主机复验时，分别使用两个注册令牌、独立 clone 与本地根目录，通过两条已授权隧道同步启动 `watch`，查看同一运行只有一个当前实例，停 A 之后由 B 换代并拒绝 A 的旧回执。不要在两台设备间复制个人账号目录。

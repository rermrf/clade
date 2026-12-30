# M4 · 设备与隔离执行

[运行入口](../../README.md) · [审批前置](../m3/README.md) · [协议类型](../../crates/engine/src/device.rs) · [验收](../../tests/postgres_m4.rs)

## 复验

```powershell
npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund
powershell -NoProfile -File tests\postgres\check.ps1 -M4
```

Windows PowerShell、Rust 2024、Git、Chrome、Node 和本机 Docker Compose/Buildx。脚本在独立临时集群运行，用临时 Git 仓库和虚拟认证器完成真实浏览器审批。两个不同主机名、独立令牌的 Linux 客户容器各自构造 HTTP 请求，经标准输入输出隧道和宿主机屏障并发认领。实际的 `clade-agentd` 进程分别执行 Prettier 和 Codex。测试模型仅返回固定的合成事件流；不会调用云端、访问用户 Codex 配置或证明模型能写出正确代码。`execution-test` 配置只供测试，切勿在真实工作流中将其作为模型服务。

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

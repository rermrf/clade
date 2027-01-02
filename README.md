# Clade

Clade 是一个 Rust 2024 workspace。基于 [RFC](docs/Clade-Rust-RFC.md) 的 M0–M5，M5.5.1 新增了非 CSV 需求、设计和计划的草稿读写。已有执行和交付流程仍使用原有审批与验证契约。阶段记录见[实施计划](docs/changes/clade/plan.md)。

## M5.5.7 通用可信交付

存储 v14 在显式登记的隔离目标上支持条件合并、按构建键读回制品、预发布、逐项验收、实施附录和分别签署的提升与回退。结果未知时只能查证原意图。旧版许可与 CSV 路径继续使用原协议。参见[命令与恢复](fixtures/m5-5/delivery/README.md)和[验收边界](docs/changes/clade-m5-5/plan.md#s7-record)。正式送审只接受独立 delivery 许可、逐笔独立对账、原始冷验和评审签名及同源托管绑定。真实托管与生产未启用。

## M5.5.G5.5 Codex 自主开发实验

用固定版本的真实 Codex App Server 和本机合成回复，在隔离 Rust 微仓中演练读取、局部编辑、失败诊断、复测、Diff 确认与封存。默认关闭，实验没有外部模型通道或交付资格。参见[复验命令与故障恢复](fixtures/m5-5/README.md#codex-offline)和[正式双引擎 B0 记录](docs/changes/clade-m5-5/plan.md#g55-b0)。离线 A1–A5 已完成。[A6 启动与对账](docs/changes/clade-m5-5/a6-readiness.md)说明了独立的 OpenAI Responses 网关、具名兼容服务、双授权、费用预占与盲样实验。兼容服务可独立签定 Responses 或 Chat Completions。已完成无费联调，真实出站默认关闭。需换用受限身份、核实 HTTPS 地址和费率、完成独立签署后再验证真实推理、自主修复和人工审查。

## M5.5.G5 服务契约

用 `cargo test --locked --offline -p clade-store --test service` 复验托管、独立检查、推理计量和交付的隔离契约。[联测说明](fixtures/m5-5/README.md#service-contracts)另用 G3 的本地候选、真实 Rust 验证和独立浏览器签署。G5 的隔离契约不产生正式调用资格，v13 旧记录按原协议读取。

## M5.5.G4 合并许可恢复

同一候选的未发送许可自然过期后，可在证据和权限仍有效时重新申请、独立三审并签署。可能已发送的意图只允许核对，当前没有产品合并发送器。升级前请先读[许可状态和恢复边界](fixtures/m5-5/README.md#permit-recovery)。

## M5.5.G3 本地多轮开发

`clade-agentd agent-once` 使用独立模型许可和无工具的结构化适配器，逐轮取章、读源码、编辑、测试、确认 Git 差异并封存。Local 取证可以在没有 GitHub 绑定的情况下生成本地提交、复核并独立验证。仓内的[合成对端与复验说明](fixtures/m5-5/agent/README.md)只验证协议，未执行真实推理。当前状态见[专项计划](docs/changes/clade-m5-5/plan.md#g3-b0)。

## M5.5.G2 受控单次执行

`clade-agentd processed-once` 按登记版本执行 Rust、Go 或 TypeScript 的固定自测入口。模型按需读取已授权片段，编译器只读单独签定的输入。设备自测只供参考，独立验证从封存的 Git 提交重建。真实 Clade CLI 冷编译使用单独登记的离线 Rust 池。见[镜像准备、运行与验收](fixtures/m5-5/processors/README.md)和[阶段记录](docs/changes/clade-m5-5/plan.md#g2-final)。本阶段使用合成单轮回复。

## M5.5.G1：原生 Git 基线

工作区所有者可通过 `clade baseline` 登记原生 SHA-1 或 SHA-256 的完整只读基线，按不可变引用复验、保留和回收。`clade-agentd native-once` 仅处理显式新版授权，仍沿用受控试验编辑器。见[登记与恢复步骤](fixtures/m5-5/README.md#native)。

## M5.5.6：从候选生成提交，独立批准送审与合并

受控工作进程通过 `clade publish` 从封存件重建真实 Git 对象和完整 Diff。`publish.request` 与 `merge.request` 分别申请送审和合并，必须在浏览器独立签署。未决写只允许核对；`publication.get` 显示候选、提案和证据。隔离试验使用临时裸库和本机协议服务，**不连接真实 GitHub，不发送合并请求**。见[操作、隔离条件与恢复](fixtures/m5-5/README.md#publication)。

## M5.5.5：隔离多文件编辑与候选封存

试验工作单可签署独立编辑能力。`clade-agentd once` 按 B 和授权范围组装原文，受控宿主应用结构化编辑，并在独立只读容器自测。封存后可通过 `work.get`、`candidate.verify`、`candidate.object` 复查候选树、差异和文件内容。**自测不是可信 CI，封存不产生目标提交、分支或 PR。** 首版仅限 SHA-256 Git 小型文本仓库与已登记的离线镜像。见[运行条件、测试和恢复](fixtures/m5-5/README.md#candidate)。

## M5.5.4：在租约内按章读取

只读录制路径仅对显式登记并重新签批的试验工作单开放，使用 `clade.device.v2`。设备通过 `clade-agentd context fixtures/m5-5/reader-cap.json` 领取必需输入、选读章节并向本机录制端提交一轮输入。用 `work.get` 核对来源、预算和输入摘要。没有真实推理、文件写入或候选封存。见[只读试验、协议及恢复](fixtures/m5-5/README.md#reader)。

## M5.5.3：先审批本地开发，再单独审批交付

在管理员已登记的专用工作区，`work.propose` 只需基线和精确绑定，不需要目标提交或 PR。三名独立评审和非作者签批人在浏览器用通行密钥分别决定，`work.get` 可查到 `queued`。**未显式获准的工作单只排队，不向设备投递，不授权外部写入。** 送审、合并、提升和回退仅用隔离试验快照验证规则。见[工作单示例、权限与恢复](fixtures/m5-5/README.md#work)。

## M5.5.2：配置和动态验收契约

在 `clade.project.v1` 下用 `profile.put`、`acceptance.put` 冻结版本，再用 `plan` 绑定任务。配置只可选择管理员已登记的能力。`frozen` 是记录不可变，**不是批准、执行或交付资格**。详见[试验样例、协议和迁移](fixtures/m5-5/contracts/README.md)。

## M5.5.1：通用项目草稿

在已有专用本地 PostgreSQL 配置下，按[图书目录样例](fixtures/m5-5/README.md)依次执行 `migrate`、`apply` 和 `query`。`clade.project.v1` 草稿不要求分页字段，保存草稿不会批准、调度或交付。旧版 CSV 入口及离线重放保留。隔离回归用 `powershell -NoProfile -File tests\postgres\check.ps1 -M1`。

**升级**：当前存储版本为 **12**（不是 M6 阶段）。各里程碑中的版本号指其交付时版本。升级前停写、停分发、备份并核对未决意图；用原安装类型执行 `clade migrate`，勿混用旧客户端或直接降版本。升级及回退限制见[操作说明](fixtures/m5-5/README.md)。

## M5：可信交付

在有本机 Linux amd64 Docker、Chrome、Node.js 和 Rust 工具链的 Windows 上运行：

```powershell
npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund
powershell -NoProfile -File tests\postgres\check.ps1 -M5
```

脚本用独立 PostgreSQL、容器内的合成 Git 仓库和 GitHub REST 测试端实演超时核对、预演拦截、冒烟失败、生产审批和回退。测试只切换临时容器内的文件，不需要云账号或真实发布权限。`delivery-lab` 不是线上配置。详见 [M5 接口、证据和恢复](fixtures/m5/README.md)。

## M4：执行网络

使用本机 Linux amd64 Docker 引擎、Git、Chrome 和 Node.js，在项目根目录运行：

```powershell
npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund
powershell -NoProfile -File tests\postgres\check.ps1 -M4
```

脚本自动构建执行镜像，启动独立 PostgreSQL 和内部 Responses 测试端，通过真实 Chrome 审批后验证两个隔离的 Linux 客户端、Codex App Server 和 Prettier。无需个人 Codex 凭据。首次构建需要下载公开依赖。详见 [M4 设备、权限、恢复与验收](fixtures/m4/README.md)。

追加 `-Handoff` 可让两个本机 `clade-agentd` 进程用独立 Git 副本争抢任务并等待租约自然到期。M4 双引擎验收使用 `-M4 -Handoff -PeerDocker`：需要预先核定的本地离线镜像和 Rust 的 `x86_64-unknown-linux-musl` 目标，会显式启动**临时特权 DinD 容器**，只在受信测试机运行。普通 `-M4` 不会开启该特权服务。可选的物理主机模式使用独立参数 `-Peer`，详见[双机验收指南](fixtures/m4/README.md#handoff)。

原 M3 及更早的数据库先停写、备份，再用新的 `clade migrate` 升级到存储版本 4。原来只使用示例短提交名的 M3 卡可查阅，但不能用于真实工作树调度。M4 不做 CI、合并或发布。

## M3：浏览器审批

Windows 下首次体验可用 [独立预览脚本](fixtures/m3/preview.ps1)。在项目根目录执行，需 Docker Compose 和支持通行密钥的浏览器。已有预览运行时只需执行第二条。

```powershell
powershell -NoProfile -File fixtures\m3\preview.ps1
powershell -NoProfile -File fixtures\m3\preview.ps1 -Invite safety
```

访问 `http://localhost:7310/`，选择“首次注册”，使用账号 `safety` 和本机命令返回的一次性邀请。另三个职责是 `simplicity`、`source`、`approver`。预览使用独立的真实 WebAuthn 安装和临时 PostgreSQL 卷，**不要填入生产数据**。结束时由操作者执行 `powershell -NoProfile -File fixtures\m3\preview.ps1 -Stop`，仅销毁该预览的服务与数据。详见 [M3 指南](fixtures/m3/README.md)。

复验使用本机 Chrome、Node.js、锁定的 Playwright Core 和隔离的 Docker PostgreSQL：

```powershell
npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund
powershell -NoProfile -File tests\postgres\check.ps1 -M3
```

**升级提示**：M1/M2 库须先停写、备份，再以原配置运行 `clade migrate`。存储版本升至 3 后，旧客户端不能在线访问。模拟库不能转换为正式库；正式配置的 `serve` 只监听本机，不接入外部执行或发布。

## 运行

准备支持 Rust 2024 Edition 的 Rust 工具链和 Cargo。在本目录（包含 `Cargo.toml`）执行：

```sh
cargo run --quiet
```

当前版本的标准输出：

```text
clade 0.1.0
```

重放示例（无需数据库、账号或网络服务）：

```sh
cargo run --quiet --locked -- replay fixtures/m0/csv-r7.json
cargo run --quiet --locked -- replay fixtures/m0/csv-r8.json
cargo run --quiet --locked -- replay fixtures/m0/csv-r8.json --duplicate 3
cargo run --quiet --locked -- replay fixtures/m0/csv-r8.json --delay 1 10
```

第一条报告旧交工被拒，第二条核对合并结果并记录 `m2`。后两条分别重复超时通知、让交工迟到至租约截止。**退出 0 表示重放完成，不代表每个事件被接受**。详见 [v1 样例、拒绝名与测试矩阵](fixtures/m0/README.md)。

## M1：从需求到模拟合并

开发和测试所需的中间件通过 **Docker Compose** 启动。M1 和 M2 文档操作需要 PostgreSQL，使用 [compose.yaml](compose.yaml) 中的 `postgres:17.12-bookworm`。宿主机不用安装 PostgreSQL。请先启动支持 Linux 容器的本地 Docker 引擎，确保 `docker compose` 支持 `up --wait`。无参数启动、M0 离线重放和普通 `cargo test` 不需要 Docker。

**只跑验收**：在项目根目录执行下列命令，脚本会自动创建临时数据库、运行 [M1 集成测试](tests/postgres_m1.rs) 并清理，不用预先启动开发库或配置密码。

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -M1
```

**手动体验**：在同一个 PowerShell 窗口设置开发库连接参数和本地专用密码，启动数据库后按 [M1 示例](fixtures/m1/README.md) 执行 `migrate` 和后续操作。

```powershell
$env:CLADE_PG_USER = 'clade'
$env:CLADE_PG_DATABASE = 'clade'
$env:CLADE_PG_PORT = '55432'
$env:CLADE_PG_PASSWORD = [Net.NetworkCredential]::new('', (Read-Host 'Local PostgreSQL password' -AsSecureString)).Password
docker compose up --wait --wait-timeout 60 postgres
```

默认只发布到 `127.0.0.1:55432`。端口冲突时先修改 `CLADE_PG_PORT` 再启动。用完在同一窗口运行 `docker compose down`，保留开发数据卷；再次启动使用首次初始化的账号和密码。不要加 `--volumes`，否则会删除数据。开发库只用于本机模拟，凭据不要写进仓库。

`clade migrate` 初始化专用数据库和工作区；`apply` 提交带请求 ID 的变更；`query` 读取历史、路径规则、运行与审计；`work` 仅在模拟安装中推进一个发件箱任务。**没有命令行批准接口**。默认构建不包含模拟审批器；即使启用 `simulation` 构建特性，正式配置和正式数据库也不能使用它。此阶段不连接真实代码托管、CI、Agent 或审批服务。

## M2：知识库与迁移

本机 Linux **amd64** Docker 引擎和 Buildx 就绪后，在项目根目录运行：

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -M2
```

脚本构建锁定的 LanceDB SDK 镜像，启动隔离 PostgreSQL 和无网络的 Lance 容器，执行 [M2 用例及三路评测](tests/postgres_m2.rs)，退出时移除本次容器、网络和卷。首次构建需联网拉取公开依赖。开发库与测试库始终分离。

已有 M1 数据库请先停写备份，使用相同配置执行 `clade migrate` 回填历史。参见 [M2 指南](fixtures/m2/README.md)：模板预演与确认、章节编辑和评论、仓库隔离、检索重建、降级及回退。没有 Lance 时仍可读写文档并按路径、原文查询。无需宿主机安装 Node、LanceDB 或 PostgreSQL。

## 开发检查

格式和静态检查分别需要 rustfmt 和 Clippy。默认成员为 CLI、纯引擎、`clade-store` 和 `clade-runner`。共用 `serde` / `serde_json`，引擎不依赖时钟、网络或数据库。存储使用 `postgres` 0.19 的同步事务和 JSONB 支持，当前每次调用建立一个连接；升级 `Cargo.lock` 后应重跑数据库套件。

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features --locked
```

`cargo test` 覆盖纯引擎、假提供方与真实 CLI 进程。**外部套件另行运行**：开启所有特性时显示为 `ignored` 的数据库及执行器用例由 `-M1`、`-M2`、`-M3`、`-M4` 和 `-M5` 分别执行。M0 的两会话交错试验使用容器内的 `isolationtester`：

```powershell
powershell -NoProfile -File tests\postgres\check.ps1
```

[脚本](tests/postgres/check.ps1) 为每次测试分配独立 Compose 项目、随机密码和回环端口，不复用开发库。M0 逐行核对[交错试验](tests/postgres/advance.spec)的[预期轨迹](tests/postgres/advance.out)，出现 `PASS` 且进程返回 0 才算通过。各套测试结束时均移除本次的容器、网络和临时卷。升级镜像时请复验六套测试，特别是 `isolationtester` 路径。

## 项目协作

从 `clade/` 打开项目，先读 [开发约定](AGENTS.md)。三个项目技能可按任务单独使用：

| 技能 | 示例 |
| --- | --- |
| [`$project-research`](.agents/skills/project-research/SKILL.md) | 比较两种技术方案，列出依据和适用条件。 |
| [`$project-spec`](.agents/skills/project-spec/SKILL.md) | 把已确认的需求拆成可验收的开发阶段。 |
| [`$project-impl`](.agents/skills/project-impl/SKILL.md) | 实现计划中的指定阶段，运行检查并复核改动。 |

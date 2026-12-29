# Clade

Clade 是一个 Rust 2024 workspace。当前实现 [RFC](docs/Clade-Rust-RFC.md) 的 **M1 首条完整路径**：在 PostgreSQL 中记录需求、设计修订、计划、审批依据、运行与审计，使用假执行器走到模拟合并回执。M0 离线重放仍可独立运行。阶段记录见[实施计划](docs/changes/clade/plan.md)。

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

最快验证方法是使用一次性 PostgreSQL 17 实例。Windows 下在项目根目录运行（替换为本地工具目录，含 `bin\initdb.exe` 和 `bin\pg_ctl.exe`）：

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -PgRoot 'C:\tools\postgresql-17' -M1
```

脚本初始化独立临时集群，运行 [M1 集成测试](tests/postgres_m1.rs) 并关停清理，不需要现有数据库或账号。`-M1` 不要求安装 `isolationtester`。手动体验请看 [M1 配置、JSON 命令与逐步示例](fixtures/m1/README.md)。

`clade migrate` 初始化专用数据库和工作区；`apply` 提交带请求 ID 的变更；`query` 读取历史、路径规则、运行与审计；`work` 仅在模拟安装中推进一个发件箱任务。**没有命令行批准接口**。默认构建不包含模拟审批器；即使启用 `simulation` 构建特性，正式配置和正式数据库也不能使用它。此阶段不连接真实代码托管、CI、Agent 或审批服务。

## 开发检查

格式和静态检查分别需要 rustfmt 和 Clippy。默认成员为 CLI、纯引擎与 `clade-store`。共用 `serde` / `serde_json`，引擎不依赖时钟、网络或数据库。M1 使用 `postgres` 0.19 的同步事务和 JSONB 支持，避免通过 shell 拼接 SQL，也不要求单命令 CLI 自行管理 SQLx 异步池。代价是传递引入 Tokio 与 PostgreSQL 协议依赖，当前每次调用建立一个连接；升级 `Cargo.lock` 后应重跑两个数据库套件。

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features --locked
```

`cargo test` 覆盖纯引擎、假提供方与真实 CLI 进程。**两个 PostgreSQL 套件另行运行**：开启所有特性时显示为 `ignored` 的数据库用例由上面的 `-M1` 命令显式执行。M0 的两会话交错试验仍需 PostgreSQL 17 完整工具目录（另含 `lib\pgxs\src\test\isolation\isolationtester.exe`）。两个脚本入口均应在未设置 `PGPASSWORD` 的独立 PowerShell 进程执行：

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -PgRoot 'C:\tools\postgresql-17'
```

[脚本](tests/postgres/check.ps1) 用随机口令和本机回环端口创建一次性集群，隔离测试客户端继承的 `PG*` 配置，运行[交错试验](tests/postgres/advance.spec)，逐行核对[预期轨迹](tests/postgres/advance.out)，最后关停并清理临时目录。不要对现有数据库执行该试验。出现 `PASS` 且进程返回 0 才算通过。普通客户端安装若缺少隔离测试工具，请使用含该工具的完整构建。

## 项目协作

从 `clade/` 打开项目，先读 [开发约定](AGENTS.md)。三个项目技能可按任务单独使用：

| 技能 | 示例 |
| --- | --- |
| [`$project-research`](.agents/skills/project-research/SKILL.md) | 比较两种技术方案，列出依据和适用条件。 |
| [`$project-spec`](.agents/skills/project-spec/SKILL.md) | 把已确认的需求拆成可验收的开发阶段。 |
| [`$project-impl`](.agents/skills/project-impl/SKILL.md) | 实现计划中的指定阶段，运行检查并复核改动。 |

# Clade

Clade 是一个 Rust 2024 workspace。当前实现 [RFC](docs/Clade-Rust-RFC.md) 的 **M0 契约与模拟**：用 CSV 导出的两次设计修订演示离线事件重放。`clade` 只读日志；`clade-engine` 只计算状态和意图，不审批、不访问网络、不执行合并。阶段记录见[实施计划](docs/changes/clade/plan.md)。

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

## 开发检查

格式和静态检查分别需要 rustfmt 和 Clippy。workspace 的默认成员包括 CLI 与引擎。二者共用 `serde` 的类型派生；CLI 和测试用 `serde_json` 读写 JSON，避免手写解析和转义。依赖版本由 `Cargo.lock` 固定；升级时复跑样例与反例。M0 的单命令由标准库解析，未引入 CLI 框架、数据库客户端或异步运行时。

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
```

`cargo test` 覆盖纯引擎、假提供方与真实 CLI 进程。**真实并发试验单独运行**，不是跳过失败的替代路径。Windows 上需 PostgreSQL 17 完整工具目录（含 `bin` 下的 `initdb`、`pg_ctl` 和 `lib\pgxs\src\test\isolation\isolationtester.exe`），在未设置 `PGPASSWORD` 的独立 PowerShell 进程执行，替换示例路径：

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

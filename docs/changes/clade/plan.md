# 实施计划 · Clade

依据：[RFC 001 §7](../../Clade-Rust-RFC.md)、[调研](research.md)、[工作流与事务](workflow.md)。原先没有独立的阶段计划，以下沿用 RFC 的里程碑，编号 M0-A1 至 M0-A5 对应其中五项可执行任务。

| 阶段 | 交付边界 | 依赖 | 状态 |
|---|---|---|---|
| M0 契约与模拟 | 单运行离线重放、并发试验、冻结 v1 样例 | Rust 2024、隔离 PostgreSQL | 已完成（2026-12-29） |
| M1 首条完整路径 | 从需求到模拟合并的在线业务路径 | M0 | 待办 |
| M2–M6 | 知识库、流程与审批、执行网络、可信交付、运营；范围见 RFC §7 | 前序阶段 | 待办 |

## M0 · 预期和验收

起点：2026-12-29，`clade 0.1.0`，无 Git 元数据，原 `cargo test --locked` 0 例，`cargo run --quiet --locked` 输出 `clade 0.1.0`、退出 0。已有 RFC 与五份调研资料保持不变。

| 顺序 | 位置和预期行为 | 验收 | 检查方式 |
|---|---|---|---|
| 1 | 根 workspace 与纯引擎；各类 ID 独立，版本固定，保留无参输出 | M0-A1 | Cargo 元数据、类型和输入测试、启动回归 |
| 2 | CSV 场景只模拟一个运行、一份设计、一座仓库；由夹具提供时钟和事件 | M0-A2 | 正常路径、无效版本、过期、修订、取消、乱序 |
| 3 | CLI 只读重放，报告状态、拒绝、意图和待核对动作；自动构造重复和延迟 | M0-A3 | 同输入逐字节一致，重复不再发意图、迟到不能交工 |
| 4 | 隔离 PostgreSQL 中证明两执行者只能一人推进；假提供方丢失成功响应后只核对 | M0-A4 | 两连接真实竞争及唯一约束，另用内存假提供方统计调用次数 |
| 5 | 冻结 v1 JSON、拒绝名和测试矩阵；独立只读审查后复验 | M0-A5 | 样例对照、fmt、Clippy、测试和构建 |

不实现 M1 的业务存储、审批、文档修改、执行器、发件箱和服务。并发试验不是正式迁移；所有输入仅代表模拟事实，不提供真实业务授权。

## 阶段交付 · M0

2026-12-29 · [冻结契约与测试矩阵](../../../fixtures/m0/README.md) · [运行与复现](../../../README.md) · 独立只读审查与修复复核已完成，M0-A1 至 M0-A5 全部通过

环境：Windows、Rust/Cargo 1.91.1、PostgreSQL 17.12。原目录没有 `.git`，按起点文件清单与内容核对变更。根 `Cargo.toml`、`Cargo.lock`、`src/main.rs`、`README.md` 更新；新增 `crates/engine/`、`fixtures/m0/`、`tests/` 与本计划。原 RFC、调研、协作约定不改。

| 验收 | 命令或复现步骤 | 关键结果 | 判断 |
|---|---|---|---|
| M0-A1 | `cargo metadata --locked --no-deps --format-version 1`、`cargo tree --workspace --locked`、`cargo run --quiet` | 两个 2024 默认成员；引擎仅依赖 serde，运行无时钟、网络或数据库接口；无参 `clade 0.1.0`，退出 0 | 通过 |
| M0-A2 | `cargo test --locked -p clade-engine --test replay` | r7 拒旧交工、修订阻断合并，过期、取消、换代、角色、目标、去重、乱序和版本反例可重现 | 通过 |
| M0-A3 | `cargo test --locked --test cli` | r7/r8 与冻结样例相符且多次输出字节相同；重复无新意图，延迟可触发过期、乱序或留下确切待核对动作 | 通过 |
| M0-A4 | [README 中的 PostgreSQL 命令](../../../README.md)；`cargo test --locked -p clade-engine --test provider` | 三组交错均观察到等待：先提交者推进 1、后者 0，交换顺序结论相同；先回滚则 B 接手。最终 demo 仅 1 条成功记录，另一工作区不变。假远端合并调用、生效、匹配核对各 1 次 | 通过 |
| M0-A5 | `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`、`cargo build`、独立复核 | [契约](../../../fixtures/m0/README.md)冻结 11 个拒绝名和 8 个 CLI 错误名；21 个测试通过（重放 14、假提供方 1、CLI 6），0 失败、0 忽略；格式、Clippy、构建通过 | 通过 |

### 核实与复验

| 等级与位置 | 输入及影响 | 核实结果、修复或延期理由 | 复验 |
|---|---|---|---|
| 自测 P2 · `src/main.rs::parse_log` | 位置数组替代对象、`{"executor":null}` 替代角色字符串，原 CLI 仍退出 0 | 复现。先从原字节做类型检查以保留重复键错误，再按 v1 的命名 JSON 形状校验；不要求字段顺序 | `log_errors_are_bounded_and_do_not_echo_input` 先失败后通过，涵盖重名键和 1 MiB 两侧 |
| 独立 P2 · `tests/postgres/check.ps1` | 继承 `PGSSLMODE=require` 时客户端连接失败 | 复现退出 1。改为仅在测试客户端的子进程环境中清除继承的 `PG*` 并注入临时密码，设等待上限 | 同时设置 `PGSSLMODE=require`、`PGOPTIONS=-c default_transaction_read_only=on`、不存在的 `PGSERVICE`，三组交错仍通过 |
| 独立 P3 · `src/main.rs`、`Log::injection_index` | `4294967296` 在 32 位可能被判为 `usage` | 核实原下标依赖 `usize`。先按 `u64` 解析，通过日志校验后再检查转换与范围 | CLI 两选项均验证 2³²、`u64::MAX` 为 `invalid_injection`；超出 `u64` 为 `usage`。`cargo check --workspace --locked --target wasm32-unknown-unknown` 通过，仅交叉编译检查，未在 32 位执行 |
| 独立 P3 · `tests/postgres/advance.spec` | 原唯一键正确，但未区分含 run 或缺 source 的错误约束 | 补同运行异来源同 ID 成功、同来源跨运行同 ID 拒绝两个独立探针 | 在临时副本分别把 run 加入键、把 source 移出键，都在 setup 退出 1；正确键通过 |
| 独立 Q1 · `Log` 与 v1 文件边界 | 直接派生的 `Deserialize` 不等于严格文件解析 | RFC §7 冻结的是 CLI JSON；在 `Log` 类型文档和契约中写明两层职责，不引入引擎 JSON 运行时依赖 | CLI 形状反例及引擎类型测试 |

独立只读 Review Agent 直接审阅了 workspace、引擎、入口、夹具、测试和文档，未发现 P0/P1 问题。修复后由同一审查者逐项静态复核，确认 1 项 P2、2 项 P3 与 1 项边界澄清均可关闭。动态验证由实施者执行：修复后重跑上表检查和真实 PostgreSQL 试验；另通过 `cargo fmt --all --check`、`cargo clippy --workspace --locked --all-targets -- -D warnings` 与拒绝警告的 `cargo doc --workspace --locked --no-deps`。Cargo 提示用户目录旧 `config` 文件名已弃用，未动全局配置。

**恢复方式**：没有业务迁移和在线分发；重放只读，去掉注入参数即可重放原文件。数据库脚本仅涉及临时集群，正常退出即关停清理。若回退构建，将本次 4 个既有文件按起点成组恢复，并移除本次新增的引擎、样例和测试，保留其他工作及阶段记录。

**未验证和接续**：T03 只验证内建 v1 与重复投递，T05/T06/T09 只验证模拟边界及单步 PostgreSQL 竞争，不等于所有上线反例通过。多版本解释器、正式存储、权限、真实提供方与其他平台运行未验证。下一步仅在授权启动 M1 后，先确定文档修订和权威代次的事务边界，沿用两份 CSV 日志作回归。

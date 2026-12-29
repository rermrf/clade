# 实施计划 · Clade

依据：[RFC 001 §7](../../Clade-Rust-RFC.md)、[调研](research.md)、[工作流与事务](workflow.md)。原先没有独立的阶段计划，以下沿用 RFC 的里程碑，编号 M0-A1 至 M0-A5 对应其中五项可执行任务。

| 阶段 | 交付边界 | 依赖 | 状态 |
|---|---|---|---|
| M0 契约与模拟 | 单运行离线重放、并发试验、冻结 v1 样例 | Rust 2024、隔离 PostgreSQL | 已完成（2026-12-29） |
| M1 首条完整路径 | 从需求到模拟合并的在线业务路径 | M0 | 已完成（2026-12-29） |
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

## M1 · 预期和验收

起点：2026-12-29，Git `d820917`，工作区干净。`cargo test --locked --offline` 基线 21 通过。依据 RFC §2、§4、§5、§6.2、§7 与[修订和路径调研](knowledge.md#sec2)、[事务调研](workflow.md#sec5)，本次只做 M1。入口 `src/`、纯逻辑 `crates/engine/`、PostgreSQL 应用与迁移 `crates/store/`、集成验证 `tests/`、样例 `fixtures/m1/`。

| 验收 | 预期行为 | 验证 |
|---|---|---|
| M1-A1 | 需求、设计和计划分版保存；冻结后只能发起修订。工作区内请求幂等、同基线写只有一方成功 | 真实 PostgreSQL 并发、历史读取、冲突和重试 |
| M1-A2 | 按仓库和规范相对路径取有效规则；修订立即撤销旧资格，重绑后不接受旧回执 | r7→r8、跨路径/工作区、迟到交工与合并 |
| M1-A3 | 固定流程、隔离的模拟审批与假执行器；审批绑定具体版本，验证绑定提交；正式配置不能启用模拟审批 | 无批准命令，默认构建和正式配置反例，证据缺失/失效反例 |
| M1-A4 | 同事务记录推进、意图与审计；中断可恢复，远端成功丢响应只核对，禁止重复合并 | 重启、双工作者、事务回滚、未知结果及修订竞速 |
| M1-A5 | 最小 JSON CLI 从 IDEA-12 到模拟合并回执；可核查版本、证据、拒绝与因果；M0 不变 | 隔离数据库全流程、既有测试及工程检查、独立只读审查与复核 |

不实现 M2 章节、评论、检索或迁移导入，也不接入真实审批、Agent、代码托管与发布。

## 阶段交付 · M1

2026-12-29 · [运行指南](../../../README.md) · [CLI 与 CSV 示例](../../../fixtures/m1/README.md) · [数据库用例](../../../tests/postgres_m1.rs) · 独立只读审查与修复复核已完成，M1-A1 至 M1-A5 全部通过。

环境：Windows、Rust/Cargo 1.91.1、PostgreSQL 17.12。`crates/engine/src/fixed.rs` 负责路径、版本绑定和证据判断，沿用 M0 的 v1 状态机；`crates/store/` 负责迁移、事务、发件箱与模拟器；`src/online.rs` 提供 `migrate`、`apply`、`query`、`work`。新增同步 `postgres` 驱动及 JSONB 支持的取舍见运行指南。M0 冻结样例未更改。

下表的 **PG-M1** 指在根目录执行 `powershell -NoProfile -File tests\postgres\check.ps1 -PgRoot 'C:\tools\postgresql-17' -M1`，将 `-PgRoot` 换成本机工具目录。脚本用临时集群显式执行全部 12 个数据库用例，每次调用 CLI 都启动新进程。去掉 `-M1` 则执行 M0 的 `isolationtester` 试验。

| 验收 | 命令或复现步骤 | 关键结果 | 判断 |
|---|---|---|---|
| M1-A1 | PG-M1：并发 `patch`、重试同 ID、改写历史、撤销工作区所有权 | 同基线仅一次创建 r2，另一方得到 `revision_conflict` 和 `/draft/body`；重复返回原结果，异载荷报冲突。历史更新被拒，撤权后连缓存、历史与审计也不可读 | 通过 |
| M1-A2 | PG-M1：DES-35 从草稿逐版写至 r7，批准、认领、修订至 r8，再绑定 PLAN-9 新版 | r7 原文可查，旧规则暂停，A 的迟到交工报 `stale_binding`，运行保持 `stopped`；r8 获批后路径只返回 r8。其他仓库、工作区或重叠规则不能替代绑定 | 通过 |
| M1-A3 | `cargo test`、全特性测试、PG-M1 正式库与过期评审反例 | 无 CLI 批准入口；默认构建拒绝模拟配置，模拟构建也不能在正式配置签发批准或重标正式库。正式库批准数为 0，无模拟远端表。范围、隐私、版本或提交不符均不能放行 | 通过 |
| M1-A4 | PG-M1：双工作者、审计插入失败、过期租约、模拟远端丢响应及冲突 | 单个任务只推进一次；审计失败时修订、请求和任务一起回滚。丢响应后仅核对，合并调用、生效、核对各 1 次。结果不明或目标不符都暂停，不重发 | 通过 |
| M1-A5 | PG-M1：`csv_revision_replay_and_lost_success`、`documented_files_and_offline_replay_agree`；M0 交错试验与下列工程检查 | IDEA-12 至新运行验证前 `can_dispatch=false`，验证后为 `true`；核对后 `succeeded`、`seq=5`，无待核对目标。样例两次运行的在线报告与离线重放一致；M0 三组交错通过 | 通过 |

### 核实与复验

独立只读 Review Agent 静态审查了源码、迁移、测试、样例及文档。实施者补充回归用例，修复前 11 例中有 4 例失败，修复后全部通过。原审查者逐项复核，确认 1 项 P1、4 项 P2 均可关闭。审查者未修改代码或执行构建与测试；动态验证由实施者完成，复核后进一步加入真实锁等待和撤权测试。

| 等级与位置 | 输入及影响 | 核实结果与修复 | 复验 |
|---|---|---|---|
| 独立 P1 · `documents.rs`、`runs.rs`、`simulation.rs` | 发出合并后计划换版或重叠规则生效，迟到回执可能恢复旧运行 | 变更时同步停止受影响运行，核对时重查绑定及证据；已停止的运行只补记 `observed_commit` | `pending_receipt_cannot_revive_a_replaced_plan_or_overlapping_rule` 两种交错均保持停止 |
| 独立 P2 · `runs.rs`、`simulation.rs` | 交工过期后没有恢复路径 | 显式 `reclaim` 去重后分配新尝试和代次，交工保留原设备、尝试、代次与绑定 | `expired_submission_is_audited_and_can_be_reclaimed` 验证拒绝、审计、重领及新提交 |
| 独立 P2 · `simulation.rs` | 远端同一 PR 已有其他目标，却被误报为未知 | 先按工作区、仓库与 PR 读取，再比对完整目标，区分 `target_mismatch` 与 `outcome_unknown` | 已知冲突返回双方目标；无记录时保留待核对，补入匹配事实后可恢复 |
| 独立 P2 · `store/src/lib.rs` | 库默认 `REPEATABLE READ` 时等待行锁后仍可读到旧资格 | 统一显式 `READ COMMITTED`，拿到工作区锁后以新语句读取权威状态 | `workspace_lock_requires_a_fresh_snapshot_after_waiting` 观察到真实阻塞，持锁方撤销资格后交工报 `not_approved`，序号仍为 1 |
| 独立 P2 · `tests/postgres_m1.rs` | 只数远端记录，唯一约束可能掩盖重发 | 在测试库以 `BEFORE INSERT` 单独统计调用，另检查远端记录和核对审计 | 同一发送请求重复调用，三项计数均为 1 |
| 自测 · `tests/postgres/check.ps1` | 并行默认构建覆盖了模拟 CLI，导致集成测试失败 | `-M1` 使用独立 `--target-dir target/m1-integration` | 与默认构建并行复跑通过；最终 12 例全部通过 |

**最终检查**：`cargo fmt --check`、`cargo fmt --all --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`、`cargo build` 和设置 `RUSTDOCFLAGS=-D warnings` 的 `cargo doc --workspace --no-deps --locked --all-features --offline` 均通过。`cargo run --quiet` 输出 `clade 0.1.0`，退出 0。`cargo test` 24 例通过；`cargo test --workspace --all-features --locked --offline` 25 例通过（含前述 24 例），其中另列为 `ignored` 的数据库测试由 PG-M1 单独执行，结果为 12 通过、0 失败、0 忽略。两个数据库套件均已关停临时集群。未改用户目录下触发弃用提示的 Cargo 配置。

**恢复与兼容**：仅从 M0 无业务 schema 的状态初始化专用空库，不复用开发中间版的旧 `Submit` 任务。遇到提交结果不明，先按原请求 ID 查证，已发动作只做 `reconcile`。回退时先停用在线入口，保留数据库及备份，使用 M0 二进制离线重放；不删除 schema，不把模拟批准迁入正式库。

**边界与接续**：本次只验证本机回环连接、数据库角色所有权、单设计和模拟交付。工作区锁串行化写入，尚未验证大规模规则扫描、其他平台、远程 TLS、真实 CI、跨机恢复或灾备。没有足够实测数据缩短 RFC 的多机、权限隔离和部署估算。M2 未启动；获授权后先明确不可变修订上的章节定位和补丁冲突验收，保留本阶段回归套件。

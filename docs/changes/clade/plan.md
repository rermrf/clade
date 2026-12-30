# 实施计划 · Clade

依据：[RFC 001 §7](../../Clade-Rust-RFC.md)、[调研](research.md)、[工作流与事务](workflow.md)。原先没有独立的阶段计划，以下沿用 RFC 的里程碑，编号 M0-A1 至 M0-A5 对应其中五项可执行任务。

| 阶段 | 交付边界 | 依赖 | 状态 |
|---|---|---|---|
| M0 契约与模拟 | 单运行离线重放、并发试验、冻结 v1 样例 | Rust 2024、隔离 PostgreSQL | 已完成（2026-12-29） |
| M1 首条完整路径 | 从需求到模拟合并的在线业务路径 | M0 | 已完成（2026-12-29） |
| M2 知识库与迁移 | 章节、评论、血缘、校验、模板迁移、混合检索与评测 | M1 | 已完成（2026-12-30） |
| M3 流程与审批 | 版本化流程、独立评审、人员权限、浏览器审批与工作区 | M2 | 已完成（2026-12-30） |
| M4 执行网络 | 设备、租约、执行器、工作树与预算 | M3 | 已实现，本机双容器通过，跨主机待验证（2026-12-30） |
| M5–M6 | 可信交付、运营；范围见 RFC §7 | 前序阶段 | 待办 |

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

下表的 **PG-M1** 指在根目录执行 `powershell -NoProfile -File tests\postgres\check.ps1 -M1`，去掉 `-M1` 则执行 M0 的 `isolationtester` 试验。脚本用临时数据库显式执行全部 12 个 M1 用例，每次调用 CLI 都启动新进程。

**环境更新（2026-12-29）**：初次验收使用 Windows 临时 PostgreSQL 17.12 实例。随后将开发和测试统一切换为 [Docker Compose](../../../compose.yaml)，移除宿主机 `-PgRoot` 参数。用 `postgres:17.12-bookworm` 复验 M0 三组交错和 M1 全部 12 例，均通过。另在隔离项目中确认 `docker compose down` 后重新启动能读回 IDEA-12；测试脚本只清理本次随机项目的卷。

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

**边界与接续**：本次只验证本机回环连接、数据库角色所有权、单设计和模拟交付。工作区锁串行化写入，尚未验证大规模规则扫描、其他平台、远程 TLS、真实 CI、跨机恢复或灾备。没有足够实测数据缩短 RFC 的多机、权限隔离和部署估算。M1 交付时尚未启动 M2；其后续实施与复验见下文。

## M2 · 预期和验收

起点：2026-12-29，`a3e73d6`，默认基线 24 通过。保留已有 README、计划、M1 指南、测试脚本和未跟踪 `compose.yaml` 的 Docker 改动。依据 RFC §4、§6.2、§7、T01/T02/T10/T18 与[知识调研](knowledge.md)。仅实现 M2，不接入 M3 身份或流程定义。

| 验收 | 范围及预期行为 | 验证 |
|---|---|---|
| M2-A1 | `crates/engine` 解析根标题、原文字节区间与稳定 sid。局部编辑不吞子节，删除不复用，歧义不猜 | 混合 Markdown、改名、重复标题、范围和重写反例 |
| M2-A2 | `crates/store` 原子升级 M1，基线写、历史、评论、血缘和类型校验共用修订链 | Docker PostgreSQL 旧库回填、并发、冻结、定位和恢复 |
| M2-A3 | `src` 模板目录预演、核准后原子导入、可导出；已完成不等于批准 | 原文往返、改动后拒绝、重复和失败无半批 |
| M2-A4 | 工作区隔离的 LanceDB 全文、精确向量、RRF 与重建；回查权限与当前版本，路径独立、显式降级 | Docker 删除重建、跨区、撤权、旧索引、依赖中断 |
| M2-A5 | 真实项目中英和代码名评测、兼容及交付检查 | 固定标注集、三路 Hit@5/错误版本/延迟/上下文，M0/M1 回归、工程检查、独立只读复核 |

## 阶段交付 · M2

2026-12-30 · [运行与恢复](../../../fixtures/m2/README.md) · [集成验证](../../../tests/postgres_m2.rs) · [迁移](../../../crates/store/migrations/002.sql) · 独立只读审查与修复复核完成。M2-A1 至 M2-A5 全部通过。

Windows、Rust 1.91.1 GNU、Docker Compose v5.6.1，PostgreSQL 17.12 和 LanceDB 0.40.0 在本机 Linux amd64 容器中运行。下表 **PG-M2** 指 `powershell -NoProfile -File tests\postgres\check.ps1 -M2`；将参数改为 `-M1` 或去掉分别运行 M1 和 M0。动态测试由实施者执行，不是审查者执行。

| 验收 | 命令或复现步骤 | 关键结果 | 判断 |
|---|---|---|---|
| M2-A1 | `cargo test --locked --offline -p clade-engine --test sections`；PG-M2 章节反例 | 5 个引擎用例通过，原文含 CRLF、中文、emoji 和围栏可逐字节拼回。改名可继承，重复、并列候选及删除后重建不误用旧 sid；补丁不能吞子节 | 通过 |
| M2-A2 | PG-M2：并发、评论、恢复、冻结及旧库升级；另用 `git archive a3e73d6` 的旧程序实测 | 同基线一胜一冲突，历史不改写；重复标题评论待定位、原句可读。注入 DDL 失败后无半套新表，旧修订仍有两条，排障重试成功。旧 CLI 写入的 DES-35 在新版读取一致，升级后旧 `show`、`audit` 均返回 `profile_mismatch`、退出 2 | 通过 |
| M2-A3 | PG-M2 导入反例；按指南实际预演、确认 `docs/changes/clade` 六篇文档，再读节和查询 | 预演无写入，变更后拒绝且审计和收件箱不含未确认正文；重复不重复建文档，后项冲突整批回滚，导出保留字节，无历史批准 | 通过 |
| M2-A4 | PG-M2：双工作区同名文档、单仓库隔离、删除 Lance 表、移除向量列、过期及中断重建 | 两个活动索引均只返回本区内容；撤权后历史、旧缓存、旧索引不可绕过。未隔离仓库可读、可重建。向量故障保留全文；整表丢失回退到当前头，重建后查询结果与丢失前相同 | 通过 |
| M2-A5 | 三套 Docker 验收、下列工程检查和独立静态复核 | M0 三组交错、M1 12 例、M2 12 例全部通过；未发现尚待修复的阶段内审查问题 | 通过 |

### 检索评测

`measured_import_rebuild_and_three_way_retrieval` 使用本仓库 10 篇 Markdown（133,688 字节，清单摘要 `c44ef12320b261c3c0fa4901e8931ff7fbd12c4e77b64befb8f20d7784e64f4f`），为知识调研再写一版，当前头共 115 块。AMD Ryzen 7 7700、32 GiB 主机，容器引擎报告 2 CPU、约 15.4 GiB。`ri384-cjk2-v1` 为本地共现投影；Lance 原生 BM25、穷举余弦、加权 RRF 对比。先建表，再实际删除和重建；本轮分别 577 ms、563 ms，各为单次观测，不作提速结论。

[固定查询及目标文档](../../../fixtures/m2/queries.json)含中文、英文、代码名、中英混合各 3 条。每路 3 轮，每次新 CLI 进程、数据库和容器已启动。延迟含 PostgreSQL 连接、容器 `exec`、SDK 启动、回库及输出解析；上下文为实际返回标题路径与摘录的 Unicode 字符数，不冒充某种模型的 token 数。

| 模式 | Hit@5（文档级） | 错误版本 / 返回引用 | p50 / p95 | 平均上下文字符 |
|---|---:|---:|---:|---:|
| 全文 | 36/36 | 0/168 | 284 / 295 ms | 1625.7 |
| 精确向量 | 36/36 | 0/180 | 276 / 291 ms | 1556.5 |
| 混合 | 36/36 | 0/180 | 276 / 286 ms | 1716.3 |

各组均为 9/9，重复测量不等于 36 个独立问题。语料小、目标文档有明显关键词，前五覆盖面宽；不能证明融合优于全文，也不能外推到大规模、冷启动或跨语言推理。

### 独立审查、核实与复验

Review Agent 直接阅读实际差异和新增文件，不写文件、不构建、不运行测试。初审 4 项 P1、5 项 P2 及 T10 证据缺口，复核另发现旧客户端兼容与测试端点问题。经多轮修复和独立静态复核，以下各项均关闭。

| 等级与位置 | 触发及影响 | 修复和复验 |
|---|---|---|
| P1 · `store/src/lib.rs` | 预演后文件变化，拒绝或请求冲突仍可记录新正文 | 幂等及审计只保留摘要与指纹；数据库和 CLI 审计双向核验 |
| P1 · `sections.rs` | 唯一标题与两处同名候选正文相同，错判改名 | 歧义候选参与双向竞争但不得继承；混合候选反例先失败后通过 |
| P1 · `knowledge.rs` | 唯一引文 `ON` 从 A 移到 B、BA 或长标识符后缀 | 校验完整行两侧及词边界，语境不足待定位。开关和 22 字符长键反例先失败后通过，正常前插保留定位 |
| P1、P2 · `lance.rs`、Docker 脚本 | 远程端点可能接收词项；验证中上下文切换导致镜像或注入目标不一致 | 只接受本机管道，固定构建上下文及运行和故障注入端点；远程配置拒绝，Compose 套件通过 |
| P2 · `patch_section` | 单章可绕过重写保护，EOF 无换行标题不能追加正文 | 整篇重算变更比例，限定补入标题分隔符；无标题、ATX、Setext 与 CRLF 反例通过 |
| P2 · 重建与收件箱 | 空库重建拒绝未占用请求 ID，隔离期间相同拒绝不可重放 | 统一记录业务拒绝，以 `access_epoch` 判断隔离时的缓存范围；空库、隔离后空集、异载荷均复验 |
| P2 · `index_builds` | 换代和中断留下孤表，先清扫后迟到创建仍可能漏回收 | 先登记、过期禁止激活、分批回收；未发布代保留可复扫墓碑。实测迟到建表后二次清扫和活动表查询 |
| P2 · `bridge.cjs` | 一路查询失败会丢失另一分支 | 独立收集分支状态；真实移除向量列后仍能用分词全文命中，并报告 `vector_unavailable` |
| T10、P1 · `002.sql` | 单工作区撤权证据不足，旧客户端可能绕过隔离 | 新增仓库隔离和按权威头读取的视图，升级存储版本拒绝旧客户端。两个活动索引、授权撤销、恢复及实机旧版读取均验证 |

**工程检查**：`cargo fmt --check`、`cargo fmt --all --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`、`cargo build`、`RUSTDOCFLAGS=-D warnings` 下的 `cargo doc --workspace --no-deps --all-features --locked --offline` 均通过。`cargo run --quiet` 输出 `clade 0.1.0`，退出 0。`cargo test` 32 例通过，`cargo test --workspace --locked --offline --all-features` 33 例通过（含前者），另列的 24 个外部用例已由两个 Docker 套件显式执行。临时服务和测试卷已关停清理。Cargo 旧配置文件名弃用提示仍在，未改全局设置。

**恢复和边界**：先停写、备份，再 `migrate`；升级失败回滚，成功后需回退则恢复升级前备份到隔离库，不混用旧客户端。派生索引丢失使用新请求 ID 重建。仅验证本机 Docker、角色所有权和管理员仓库隔离；不包括多人登录、实际模型服务、恶意并发替换导入目录、跨平台或灾备演练。M3 未启动；获授权后先定义流程快照和人员审批的版本绑定，再接入浏览器验证。

## M3 · 预期和验收

起点：2026-12-30，`7eb1aca`，工作区干净。`cargo test --locked --offline` 32 例通过。依据 RFC §5、§7、T03/T05/T08/T12、[流程调研](workflow.md#sec4)、[身份与评审](execution.md#sec8)。仅在本机专用数据库和 localhost 上实施，不授权真实生产操作。

| 验收 | 范围及预期行为 | 验证 |
|---|---|---|
| M3-A1 | `crates/engine` 严格加载受限 YAML，验证图、门禁和预算；版本快照可重放 | 非法图、重复键、未知处理器、跳过审批、升级与旧运行 |
| M3-A2 | `crates/store` 持久化精确候选、版本、角色、评审证据和人工升级；不允许票数覆盖阻断 | 独立角色、轮次、冲突、无效证据、版本失效和事务回滚 |
| M3-A3 | 按角色邀请开户、WebAuthn 登录和按动作重新验证，凭据撤销、过期和一次消费 | 本机 Chromium 虚拟认证器、重复断言、不同身份和权限变化 |
| M3-A4 | 响应式工作区、版本对照、评审卡及审批；正文、提交、环境变化后旧批准不能启动 | 浏览器走通正反例，核对数据库、窄屏、键盘、加载、空和错误状态 |
| M3-A5 | 保留 M0–M2 和模拟隔离，迁移、复现与回退可查 | Docker Compose 各套件、Rust 工程检查、独立只读审查和复核 |

## 阶段交付 · M3

2026-12-30 · [操作与恢复](../../../fixtures/m3/README.md) · [迁移](../../../crates/store/migrations/003.sql) · [浏览器验收](../../../tests/browser/review.cjs) · M3-A1 至 M3-A5 通过。独立只读静态审查与两轮修复复核已完成，动态测试由实施者运行。

环境：Windows、Rust 1.91.1、Docker Compose 的一次性 PostgreSQL 17.12、Node 24、Playwright Core 1.58.2、本机 Chrome 158.0.8127.109（headless，虚拟 CTAP2 认证器）。在根目录执行 `npm.cmd ci --prefix tests/browser --ignore-scripts --no-audit --no-fund` 准备浏览器测试，**PG-M3** 指 `powershell -NoProfile -File tests\postgres\check.ps1 -M3`。测试先核对集群数据目录，使用默认构建，不启用模拟批准。

| 验收 | 命令或步骤 | 关键结果 | 判断 |
|---|---|---|---|
| M3-A1 | `cargo test -p clade-engine --locked --offline workflow::`，PG-M3 途中发布 v2 | 3 个引擎用例通过；非法图、重名键、非授权边和无预算循环被拒。第一张卡仍按 v1 进入 `decide`，新卡使用 v2。重放逐项对比序号和状态 | 通过 |
| M3-A2 | PG-M3：三角色并行、争议、缺席、审计失败、重签和交叠规则 | 阻断不能被重评清除；缺席升级不可裁定放行。注入审计错误后 seq 仍为 0。同一断言并发仅一份生效，旧运行不因冲突消失恢复 | 通过 |
| M3-A3 | PG-M3：邀请、注册、登录、二次验证、登出、凭据撤销 | 5 个独立浏览器身份完成注册；过期挑战、错误来源、跨会话、过时审批及撤权拒绝。数据库审计不含邀请和断言正文 | 通过 |
| M3-A4 | PG-M3：浏览器操作版本卡，改变正文、提交、环境，检验启动门禁 | 两个精确绑定的运行能启动，异目标、重复放行和过期报告被拒。含空、忙碌及错误处理、Enter 注册、双空格路径、分页第 101 项、混合换行引文。1280 与 360 像素宽截图自动检验非空像素、图标、按钮和溢出；未人工目视截图 | 通过 |
| M3-A5 | PG-M3 迁移失败和重入，同一脚本无参数、`-M1`、`-M2`；下列 Rust 检查 | 故意冲突返回 `database_error` 并保留存储 v2，恢复后升级 v3、重复迁移成功。M0 三组交错、M1 12 例、M2 12 例、M3 一套端到端测试均通过 | 通过 |

### 审查与复验

独立 Review Agent 直接读本次实际差异、未跟踪文件和调用方，未修改、运行或委派。初审 5 项 P1、5 项 P2；第一轮复核关闭 9 项，第二轮确认引文定位两个边界均修复，无剩余阶段内发现。

| 等级与位置 | 输入及影响 | 修复与复验 |
|---|---|---|
| P1 · `runs.rs`、`simulation.rs` | 新规则覆盖同一路径后移走，旧资格可能复活 | 两种审批共享撤回逻辑；实际交错后仍 `stopped` 且未授权 |
| P1 · `runs.rs::inspect` | 同版计划改目标后仍显示首位审批人 | 按 `run_cards` 关联当次决定，分别核对两名审批人、目标和定义版本 |
| P1 · `workflow.rs` | 有阻断的首轮重评后全员无发现 | 反例原先误入 `decide`，现保留未决阻断直到人工裁定 |
| P1 · `approvals.rs`、工作区 | 角色缺席导致整卡僵死 | 服务端核对两小时期限，审批人签署升级，缺席仅可重试或拒绝；浏览器和重放均复验 |
| P1 · `postgres_m3.rs` | 迁移子进程可能继承非测试连接 | `isolated` 显式注入已核验的全部连接参数，断言 DDL 失败类型及存储版本 |
| P2 · `approvals.rs` | 同时打开的评审者被先提交者误判为过期 | 已复现；同卡同轮仅允许不同角色报告交错，裁定仍严格比较序号；真实并行通过 |
| P2 · `identity.rs` | 未注册邀请过期无法重新签发 | 仅同角色未注册、未撤销且已过期可重发，作废旧挑战，复验有效期内拒绝及到期换码 |
| P2 · `app.js`、引文校验 | 引文对象不明、超过 100 处或 CRLF 偏移错误 | 精确版本和字节核对，过多时要求附加上下文，多处须明选，LF 视图映回原文；Chrome 断言中文和 CRLF 切片 |
| P2 · 工作区列表 | 第 101 张卡无法打开 | 稳定游标分页，浏览器跨两页找到指定卡并完成处置 |
| P2 · `style.css` | 合法路径连续空格被折叠 | 等宽保留空白，读取 `innerText` 核对实际路径 |

**工程检查**：`cargo fmt --check`、`cargo fmt --all --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`、`cargo build`、拒绝警告的全特性 `cargo doc --workspace --no-deps` 均通过。`cargo test` 默认 35 例通过；全特性 36 例通过（包含默认），另列的 25 个外部用例已单独执行。`cargo run --quiet` 输出 `clade 0.1.0`，退出 0。未修改用户的 Cargo 配置。

**恢复与接续**：停写备份后升级。失败整笔回滚，成功后如需回退，在隔离库恢复旧备份再切换旧程序，禁止直接降存储版本。预览与集成测试独立；预览 `-Stop` 仅销毁指定预览数据。没有演练生产备份恢复。M3 只实现本机信任域内的评审 YAML 子图、邀请人员和浏览器确认，未验证物理密钥、手机、远程 HTTPS 或真实托管方目标。M4 未启动；下一步获授权后先把正式 `ready` 意图与设备能力和租约契约衔接，继续在交工前核对当前卡和权限。

## M4 · 预期和验收

起点：2026-12-30，`b17892d`，工作区干净，默认测试 35 例通过。按 RFC §6、§7、T06/T07/T16 及[协议和生命周期调研](execution.md#sec6)落实。保留运行中的 M3 预览，数据库和模型依赖仅使用隔离 Docker 环境，不读取个人模型账号、不发送真实工程内容、不触发真实交付。

| 验收 | 范围与预期 | 复验方式 |
|---|---|---|
| M4-A1 | `engine`、`store`：设备身份、能力和预算，正式运行及 outbox 接到独占租约 | PostgreSQL 双设备争抢、重复、租约到期、接管、撤权和迟到 |
| M4-A2 | `src`、`crates/runner`：设备拉取、心跳与有效进展、暂停取消、恢复和审计 | 独立设备进程、断开后按实例核对、不复活旧租约 |
| M4-A3 | 受控 Git 工作树和容器隔离 | 精确 OID、独立快照、只读写入拒绝、旧实例清理不影响新实例、脏树保留 |
| M4-A4 | Codex App Server 与第二执行器 | 真实程序、受控本机 Responses 测试端、协议异常和实物输出，不等同于云模型质量验证 |
| M4-A5 | 兼容与运维 | 工程检查、Docker 回归、独立只读审查、迁移和恢复说明 |

## 阶段交付 · M4

2026-12-30 · [操作与恢复](../../../fixtures/m4/README.md) · [网络验收](../../../tests/postgres_m4.rs) · [迁移](../../../crates/store/migrations/004.sql) · 本机验收通过。按 RFC §7 的两台机器条件，独立物理主机间的实测仍待提供第二台受控设备。未启动 M5。

**PG-M4**：在项目根目录按 README 准备 Chrome、浏览器测试依赖、Git 和本机 Docker Compose，运行 `powershell -NoProfile -File tests\postgres\check.ps1 -M4`。使用单机上两个独立 Linux 客户容器、回环 HTTP、隔离 PostgreSQL 17.12、真实 Git、Codex CLI 0.180.0 和 Prettier 3.6.2。测试使用临时合成仓库，不在本项目提交。独立只读 Review Agent 检查实际文件；动态测试由实施者运行。

| 验收 | 复验 | 观测 | 判断 |
|---|---|---|---|
| M4-A1 | PG-M4，`cargo test -p clade-engine --test replay` | 两容器不同主机名和令牌，经独立 stdio 隧道同步认领，一份租约、一份空结果。超时后新设备代次为 2；旧回执和旧缓存不能交工，拒绝保留。续租、暂停、接管、预算、撤权、修订及 v2 重放通过 | 本机通过；两台物理机未运行 |
| M4-A2 | `device_network` 中真实浏览器签署八张卡，启动正式运行、登记能力、分配任务、调用设备端点 | 重连按实例核对；轮询、暂停、恢复、取消、拒绝重放和分页可查。呈交候选后仍 `can_dispatch=false` | 通过 |
| M4-A3 | `read_only_and_late_cleanup` 和临时 Git 仓库 | 容器写只读文件被拒，无 `.git`、套接字和数据库密码；旧容器回收后新实例仍运行。含空格路径可用，格式化只改隔离树，保留改动，干净树回收 | 通过 |
| M4-A4 | `reconnect_reads_the_exact_persisted_turn`、`device_network`、Codex 单元测试 | 真实程序完成握手、建线程、执行和结果读取；关闭 stdio 后以准确 ID 恢复并读回原轮次。错误线程、迟到恢复及未知权限拒绝。模型为本地合成 Responses 流，未测付费推理 | 通过（协议与执行器） |
| M4-A5 | Docker 各阶段、M3 旧二进制迁移实演及工程检查 | M0 三组交错，M1/M2 各 12 例，M3 浏览器一套，M4 容器两例和端到端一套全部通过。另在临时 v3 库注入 `clade.devices` 冲突，升级失败后旧客户端仍可用；排除冲突后升级 v4，IDEA-12 可查、旧客户端拒绝 | 通过 |

### 独立审查及复验

初审 3 项 P1、6 项 P2、1 项 P3。首次复核关闭 8 项，补充取消与任务超时处理后再次复核，10 项全部关闭。审查者未修改、构建或运行测试。

| 等级与位置 | 输入及影响 | 修复及复验 |
|---|---|---|
| P1 · `devices.rs::control` | 最后一次接管或恢复原先错误返回已排队 | 原测试退出 0 而非 2。释放前检查次数和截止，复测 `budget_exhausted` 且原有效尝试未释放 |
| P1 · `runner/src/lib.rs` | 准备耗尽预算、暂停后仍可能启动程序 | 认领起算绝对截止，启动前重验；超期及取消与恢复同时到达测试通过 |
| P1 · `runner/src/main.rs` | 暂停、忙碌或单任务超时退出守护 | 区分可恢复状态和永久拒绝，`watch` 继续轮询，传输失败有限退避，`once` 仍报错。控制路径实测，长期驻留未压测 |
| P2 · 进展 | 交替重复条目续命 | 限定每次尝试 128 个唯一条目；A/B/A 与心跳不刷新进展，仍触发重派 |
| P2 · `replay.rs` | 释放后可复用旧 epoch | 先复现 `Accepted`，保留上次认领的双高水位后拒绝为 `StaleAttempt` |
| P2 · `runs.rs` | `controller` 与协调器同源同 ID | v2 每个事件按运行序号区分，实际同名设备停滞接管通过 |
| P2 · `codex.rs` | 错误线程同名轮次 | 恢复时再次核对线程和轮次；正向重连与错配反例通过 |
| P2 · 回收结果 | 树移除失败覆盖成功交工 | 提交后独立报告 `cleanup_error`；保留与回收分支实测，锁定失败分支静态复核 |
| P2 · 幂等冲突 | 相同 ID 更换请求无审计 | 保留原处理结果，记录冲突摘要并提交，数据库断言 1 条 |
| P3 · 设备列表 | 第 101 台不可达 | 稳定游标，实测两页 107 条，未返回令牌摘要 |

**工程检查**：`cargo fmt --check`、`cargo fmt --all --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`、`cargo build --workspace --locked --offline` 和拒绝警告的 `cargo doc --workspace --all-features --no-deps` 通过。`cargo test` 39 例、全特性 40 例通过（包含默认），另外 28 个外部测试由 Docker 脚本单独执行。无参输出 `clade 0.1.0`。未改用户 Cargo 配置。

**恢复和接续**：迁移前停写备份，回退使用隔离旧备份并重新核对租约。保留旧现场，不能确认原轮次时停止并由人处理。当前仅验证单机双容器，未验证跨物理机、真实模型输出质量、断电灾备或生产交付。下一步是用两台受控主机、独立克隆和授权隧道复验 T06、T07、T16，复查后再决定是否启动 M5。

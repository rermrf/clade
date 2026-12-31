# M5.5 审计附录 · 证据索引与 CSV 硬编码清单

[返回主报告](research.md) · 2026-12-30 · `7cf57a2a89c1d6285960f1ec2d579832204a3210`。本页 E 编号与主报告通用，区别于前期调研的局部编号。

[源码 E1–E20](#sources) · [官方资料 E21–E24](#external) · [CSV 耦合 C01–C12](#csv) · [全量命中行号](#lines)

<a id="sources"></a>

## 源码与验收证据 · E1–E20

`E/` 指 `crates/engine/src/`，`S/` 指 `crates/store/src/`，`R/` 指 `crates/runner/src/`，`D/` 指 `crates/store/src/delivery/`，`SQL/` 指 `crates/store/migrations/`。位置为基线行号，区间包括该符号最相关的调用点；其余路径从仓库根或前一个文件所在目录起算。

| 编号 | 可复查来源、符号与行号 | 观察到的行为 | 类型与局限 |
|---|---|---|---|
| E1 | [RFC 001](../../Clade-Rust-RFC.md) §1–2、§4、§5.2–5.4、§6.1–6.3、§7–8 | CSV 是一个反例驱动的场景；目标是解释具体提交为什么可交付。§5.2 还要求受信检查、独立复核；§6.2 提到 doctor | 原始意图；拟定接口不算实现 |
| E2 | [现行计划](../clade/plan.md) 5–13、29–57、73–108、122–168、182–216、227–319、333–369；[既有研究](../clade/research.md) 9–33 | 记录各阶段边界和修复。沿用[知识](../clade/knowledge.md)、[事务](../clade/workflow.md)、[执行](../clade/execution.md)的权威数据与权限分工 | 历史验收；不把早期“只有一个二进制”的快照用于当前判断 |
| E3 | [CLI](../../../src/main.rs) 40–129、[在线入口](../../../src/online.rs) 9–42、74–126；`E/contract.rs:72–137,166–186`、`E/replay.rs:48–113`、`E/transition.rs:95–283` | 无参、replay、在线命令分开；在线信封仍是 `clade.m1.v1`，离线是 v1/v2；`Manifest` 强制 PR，事件区分角色与代次 | 源码＋本轮 CLI 复现，不代表外部结果 |
| E4 | [fixed.rs](../../../crates/engine/src/fixed.rs) 5–92；[model.rs](../../../crates/store/src/model.rs) 85–138、221–279；`S/documents.rs:99–130,231–340`、`S/simulation.rs:12–83,137–235,304–318`、`S/runs.rs:141–175` | 设计必有导出范围，旧证据和 Verify 任务携带场景语义；模拟任务使用内建样本与假 head | 源码；须区分编译进类型和正式执行 |
| E5 | [workflow.rs](../../../crates/engine/src/workflow.rs) 6–230；`S/approvals.rs:94–123,223–295,414–506`；`fixtures/m3/review.yaml:1–9` | `clade/review-v1` 仅评审子图；三槽、每轮限制、人工争议处置、有界重评、事件顺序和图快照复算 | 源码＋引擎单测；不是 RFC 全流程解释器 |
| E6 | [approvals.rs](../../../crates/store/src/approvals.rs) 26–38、126–220、318–412；`S/model.rs:114–123,201–219`、`S/documents.rs:341–365`、`S/runs.rs:61–124,222–245`、`SQL/003.sql:51–71` | 卡绑定精确目标；最新序号、代次、撤销、权限和正文复核；一张卡一次运行，另开卡会退役旧运行 | 源码；不能用同一旧卡授权新 head |
| E7 | `E/sections.rs:53–58,183–325,329–400`；[knowledge.rs](../../../crates/store/src/knowledge.rs) 62–94、219–235、317–387、394–473；`S/import.rs:14–42,70–91` | 章节有稳定身份和原文区间；历史、评论、血缘、预演导入可用。类型规则只对 `Content::Page` 执行 | 源码＋章节测试；普通业务计划不是结构化验收 |
| E8 | `SQL/002.sql:76–87`、`S/documents.rs:372–451`、`S/lib.rs:222–278`；[search.rs](../../../crates/store/src/search.rs) 44–75、103–163、211–375、410–438；`S/ranking.rs:1–10,58–143`、`S/lance.rs:13–63` | 路径规则独立于索引；Lance 提名、回库复核、降级；Context 和 Search 不是同一投影 | 源码；检索评测见计划 136–148，仅 12 个不同问题 |
| E9 | `E/device.rs:7–100,112–130`、[devices.rs](../../../crates/store/src/devices.rs) 16–17、65–149、162–222、355–455；`SQL/004.sql:8–37` | `schedule` 消费 Execute，改为 v2；凭据、租约和实例控制，Poll 返回单一路径及两份正文 | 源码；没有知识工具接口 |
| E10 | [worktree.rs](../../../crates/runner/src/worktree.rs) 20–205、[container.rs](../../../crates/runner/src/container.rs) 22–140、`R/lib.rs:94–195,201–269`、[执行镜像](../../../infra/runner/Dockerfile) | 校验精确提交、工作树与单个文件，容器只见 `target.*`，干净回收，改动留在本机 | 源码；Git 工作树自身不是安全边界 |
| E11 | [codex.rs](../../../crates/runner/src/codex.rs) 16–56、71–186、190–315；`R/main.rs:10–74`、`fixtures/m4/responses.cjs:1–23`、`tests/postgres_m4.rs:325–372` | 固定 Codex 0.180.0，真实 stdio、轮次恢复与公开报告；演练以固定响应做审查、Prettier 做编辑 | 代码与既往实测；非真实模型完成开发 |
| E12 | `S/devices.rs:431–579`、`R/lib.rs:160–195`、`E/device.rs:93–99`、`tests/postgres_m4.rs:526–598` | 交工内容为 head、摘要、是否更改、报告；已修改记为 `candidate-…`；无补丁字节或新 Git 对象 | 源码；重放可重建状态，不能重建文件 |
| E13 | `S/lib.rs:98–218,288–416`、`S/identity.rs:131–176,201–268,317–429`、`src/web/mod.rs:27–91,171–252` | PostgreSQL 本机角色、工作区行锁和安装检查；浏览器挑战、设备和 webhook 各有入口 | 源码；不是组织级 IAM 或已部署公网接入 |
| E14 | [delivery/mod.rs](../../../crates/store/src/delivery/mod.rs) 92–217、350–417；`D/provider.rs:19–112` | 持久化策略、验签收件、候选筛选，I/O 后重新核对候选 | 源码；要求已有 PR 和未再改动的精确提交 |
| E15 | [provider.rs](../../../crates/store/src/delivery/provider.rs) 130–362；`E/delivery.rs:11–65` | HTTPS 客户端、受保护检查、评审、条件合并、双亲与尾行核对 | 源码；没有上游 PR 创建和受信检查签发器 |
| E16 | [引擎交付门](../../../crates/engine/src/delivery.rs) 68–158、161–275；`D/mod.rs:222–346,465–666`、`D/provider.rs:363–378` | 构建预演、证据同一性、最多三次预发布、已发标志、查询恢复和失败分类 | 源码＋纯门禁测试；网关履约另证 |
| E17 | `SQL/005.sql:10–69`、`D/mod.rs:667–767`、`S/lib.rs:270–277`、`src/web/app.js:129–180,299–306` | 环境事实与成功分离，成功预发布追加附录，精确路径反查；界面含固定 CSV 结论 | 源码；不能由附录推断已上线 |
| E18 | [release.rs](../../../crates/store/src/delivery/release.rs) 36–265、`D/mod.rs:419–463`、`S/identity.rs:227–266,409–422` | 独立 release 角色，当前部署、上次制品、时限与附录绑定；审批、发送和收据分门检查 | 源码；人为决定并非自动发布 |
| E19 | [实验端](../../../fixtures/m5/provider.cjs) 12–124、[验证器](../../../fixtures/m5/verify.cjs) 1–19、`fixtures/m5/{Dockerfile,compose.yaml}` | 临时 Git、进程与文件是真；PR 元数据、检查、保护、部署服务由本地替身提供 | 夹具；非通用构建器 |
| E20 | [浏览器用例](../../../tests/browser/delivery.cjs) 47–122、124–254、[集成入口](../../../tests/postgres_m5.rs) 9–139；`tests/postgres/check.ps1:31–43,74–81,121–158` | 手工构造设备消息、签名事件，CLI 驱动，Chrome 签署，数据库断言与故障注入 | 测试源码＋既往验收；不是单条真实 M4→M5 流水线 |

<a id="external"></a>

## 外部接口交叉核对 · E21–E24

以下为 2026-12-30 查阅的官方资料，只用于判定适配边界，不替代本仓库测试。未上传项目内容、连接真实业务端点或引入第三方实现。

| 编号 | 原始资料 | 对本项目的意义与待核实范围 |
|---|---|---|
| E21 | OpenAI [App Server](https://developers.openai.com/codex/app-server/) | 可按 CLI 二进制生成对应 JSON schema，线程、轮次、权限与事件各有协议对象。在线文档会变，不能倒推锁定版支持所有能力；接入前对 0.180.0 生成物和权限回显做兼容测试。当前只确认 E11 使用的子集。 |
| E22 | Git [worktree](https://git-scm.com/docs/git-worktree)、[diff-tree](https://git-scm.com/docs/git-diff-tree)、[commit-tree](https://git-scm.com/docs/git-commit-tree) | 工作树共享仓库数据；可信端可由树与父提交生成提交，以 `-r --raw -z --no-abbrev --no-renames` 等明确语义核对两树，另保留实际字节和可读差异。固定对象格式，不能把 Git OID、文件 SHA-256 和制品 SHA-256 互换。 |
| E23 | GitHub REST [PR 创建、列表、文件与合并](https://docs.github.com/en/rest/pulls/pulls)、[引用](https://docs.github.com/en/rest/git/refs)、[检查运行](https://docs.github.com/en/rest/checks/runs)、[分支保护](https://docs.github.com/en/rest/branches/branch-protection) | 创建 PR 与合并不是同一操作；创建成功为 201，合并 `sha` 约束 head。文件列表有分页和上限；不要仅信第一页。写入受信检查是独立权限，不能把本机 `cargo test` 当成该 App 的回执。真实组织规则、权限和 API 版本需实测。 |
| E24 | [Cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html)、[Go modules](https://go.dev/ref/mod)、[npm ci](https://docs.npmjs.com/cli/v11/commands/npm-ci/) | 锁定和离线语义、模块/供应目录、npm 安装和脚本行为各异。npm 对显式脚本的处理不同于生命周期安装；`ignore-scripts` 不是通用隔离。主报告第 4 节是候选测试矩阵，未在 Go/TS 项目复现。 |

许可与版本：沿用[既有许可记录](../clade/evidence.md) 57–72（Codex 0.180.0 Apache-2.0、Git 主体 GPL-2.0，部分文件另有声明），本机 `git --version` 为 2.55.0.windows.3。以 [engine 清单](../../../crates/engine/Cargo.toml) 的 `comrak=1.4.0`、`serde-saphyr=3.2.0` 和 [Lance 服务清单](../../../infra/lance/package.json) 的 0.40.0 为准，不照搬旧调研的候选版本。优先复用本项目已有进程/库；本次不复制第三方源码、不增加依赖。若后续分发镜像，需要逐组件复核实际版本许可证、源码/通知义务、基础镜像和模型服务数据权限；不把程序许可当作外发授权。

本轮另以 `cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc` 读取本地清单。以下是重点直接依赖的**包声明**（版本、许可、最低 Rust），不等于全依赖链或镜像的合规结论：

| 本地包 | 许可 | 声明的最低 Rust |
|---|---|---|
| axum 0.8.9 / tokio 1.55.1 | MIT | 1.80 / 1.85 |
| comrak 1.4.0 | BSD-2-Clause | 1.89 |
| serde-saphyr 3.2.0 | MIT OR Apache-2.0 | 1.89 |
| postgres 0.19.15 / hmac 0.13.0 / ureq 3.6.1 | MIT OR Apache-2.0 | 1.85 |
| webauthn-rs 0.6.3 | MPL-2.0 | 1.89 |

<a id="csv"></a>

## CSV 业务耦合与回归定位表

路径相对仓库根，行号对应基线。本节前两张表按**业务作用**合并重复读写，最后列出逐文件的**词法命中**，两表不能互相代替。前者包括没有 CSV 字样却消费该类型的路径；后者故意保留误报。下文“迁出”只指后续设计方向，不是这次修改。

### 一、进入运行语义的 CSV 假定

| 编号 | 文件、行与符号 | 实际假定、影响和处置 |
|---|---|---|
| C01 · E4 | `crates/engine/src/fixed.rs:5–10` `Scope` | `snake_case` 只有 `current_page` / `all_filtered`。这是导出语义，不是授权范围；移至 `csv-v1` 参数。 |
| C02 · E4 | `crates/store/src/model.rs:92–113,132–138,221–246` `Mutation` / `Draft` / `Content`；`documents.rs:231–300` | Design/Patch/Amend 必经 `Draft.scope`，无默认、无其他类型；修订 JSON 一并保存。普通需求可以入库，但业务设计不能诚实表示“检查开发环境”。保留旧反序列化，不给新项目编造默认页。 |
| C03 · E4 | `crates/store/src/documents.rs:99–130` `compare`；`knowledge.rs:317–388` | 冲突字段枚举包括 `/draft/scope`；章节修改只换正文、恢复可拷回旧设计快照。新契约差异必须可见，修订/恢复要连同绑定校验，不能把旧正文解释成新契约。 |
| C04 · E4 | `crates/engine/src/fixed.rs:48–66,82–92` `Evidence` / `Run::verified`；`crates/store/src/runs.rs:141–174` | `scope_ok && privacy_ok && review_ok` 与精确 manifest、base、head、path 共同决定旧证明。`inspect.can_dispatch` 是这条路径的投影，不是 M5 的允许合并结论。旧语义仅留作模拟兼容。 |
| C05 · E4 | `crates/store/src/model.rs:249–280` `Task::Verify`；`simulation.rs:40–83,86–159` | 共用任务枚举中有 `csv: String`；模拟评审返回 `reviewed_scope`，以 `h-{job}` 代提交，交工后将导出内容写入验证任务。`work` 只在模拟模式推进。保留旧发件箱读取器，禁止转为正式证据。 |
| C06 · E4 | `crates/store/src/simulation.rs:12–37,162–235,251–318` | 写死两页、alpha/hidden/beta、筛选、`title,status`、行内容、两列和 `private` 字样；验证成功且 head 不同于 base 即得模拟 `review_ok`，假合并 `m-{head}`。这些是真实运行的模拟算法，不是独立验证器；移入样例适配层，保留失败分支。 |
| C07 · E5–E6 | `crates/store/src/approvals.rs:150–190,223–285,318–374,446–462`；`src/web/app.js:168–180,247,299–306` | 审批卡经不可变修订间接引用 `Draft`，摘要字段取正文，页面直接插入 `draft.scope` 和路径；发现只引设计/计划。没有按 scope 走不同投票分支，亦未直接签署验收定义、验证器和构建策略。正文不变但配置变也应重签。 |
| C08 · E14 | `crates/engine/src/delivery.rs:11–23` `MergeContract`；`crates/store/src/delivery/mod.rs:350–401` `candidate` | 从当前绑定设计取 `draft.scope`，随单文件合并契约序列化进意图；不是从 PR 描述推测。`validate_pull` 不执行 CSV，延续到构建门才比对。改为契约引用与变更集摘要。 |
| C09 · E16 | `crates/engine/src/delivery.rs:68–103` `Preview::validate`；`crates/store/src/delivery/mod.rs:222–287`；`provider.rs:363–366` | 预演需 `suite=csv-v1`、scope 一致、单文件摘要相等。非 CSV 即使退出 0 也会 `invalid_build`。迁出业务名，保留提交、制品、退出码、变更白名单和有界重验。 |
| C10 · E16 | `crates/engine/src/delivery.rs:112–158` `Receipt::validate`；`crates/store/src/delivery/{provider.rs:367–378,mod.rs:631–666}` | 每次安装必须返回 `csv-v1` 和固定 `smoke_exit/a1_exit/a2_exit`。错误套件归目标错配，缺字段无法解码，非零退出失败。不能只改套件名；预发布、提升、回退都需按冻结清单验证。 |
| C11 · E17 | `crates/store/src/delivery/mod.rs:678–700,705–766`；`crates/store/src/lib.rs:270–277`；`migrations/005.sql:52–69` | 成功 stage 后直写 `actual.scope`、`columns=[title,status]`、`private_notes=false`。这是代码推断，不是回执中的逐项观察。表用 JSONB，本身未写死列；查询只匹配一个路径和仍生效的版本。改为按观察生成、多路径反查。 |
| C12 · E17–E18 | `crates/store/src/delivery/release.rs:36–119,122–203`；`src/web/app.js:129–166` | 数据库签署对象包含整份旧附录而没有另一个 CSV 判断。界面 147–148 把非 `current_page` 一概写作“全部命中”，固定“仅标题和状态”“冒烟、A1 和 A2 通过”。新版本必须从已验证条目渲染，未知版本不能签署。 |

### 二、应保留的业务样本和非侵入命中

| 层 | 位置与用途 | 保留或隔离理由 |
|---|---|---|
| M0 | `fixtures/m0/csv-r{7,8}.json` 及两份 `.expected.json`；`tests/cli.rs`、`crates/engine/tests/{provider,replay}.rs`、`tests/postgres/advance.{spec,out}` | 需求 ID、`tasks`、PR 12、假 head 和动作名是数据。v1 只解释事件；两套 JSON、拒绝名、顺序、去重和丢响应结果都是回归基线。 |
| M1 | `fixtures/m1/` 九份 JSON，`tests/postgres_m1.rs`，`tests/support/mod.rs:7–10` | 当前页与全量、单设计修订、旧交工、隐私和去重。`src/tasks/**` 是样例规则而非 `covers` 固定目录。 |
| M2 | `fixtures/m2/queries.json`、`tests/postgres_m2.rs:33–117,390–518`、`crates/store/src/ranking.rs:144–169`、`crates/engine/tests/sections.rs` | CSV 是检索语料、历史快照或文档内容。普通 `A<n>` 验收编号不是只允许 A1/A2。`tests/postgres_m2.rs` 用固定文档集，不能拿新文档替换旧基线。 |
| M3 | `fixtures/m3/{propose,start}.json`、`fixtures/m3/preview.ps1`、`tests/browser/review.cjs` | 提案审阅 CSV 的范围、成本和风险；复用 M1 文档。`review.yaml` 的评审图不依赖业务。设计审查不是独立代码审查。 |
| M4 | `fixtures/m4/{formatter,reviewer}.json`、`tests/postgres_m4.rs:225–370`、`tests/browser/{network,peer,handoff,handoff.test}.cjs` | 固定 `tasks` 仓、示例路径和 JSON 原始/格式化字节。实测用的是 Prettier 改 JSON、Codex 对固定响应的报告，不等价于开发导出功能。 |
| M5 实验提供方 | `fixtures/m5/provider.cjs:12–56,58–86,88–124` | `lab/tasks`、单文件、open 过滤、列、跨页开关、合成 PR/审批/检查、配置加换行作制品、固定变更清单和本地环境文件。`/control` 设置卡摘要与范围；不得当真实 CI 或部署服务。 |
| M5 验证器 | `fixtures/m5/verify.cjs:5–19` | 三条合成记录，`smoke` 检查就绪；`a1/build` 比精确输出，`a2/build` 比列与私人字样。保留为独立受控 CSV 验证器；并非任意程序的隐私证明。 |
| M5 串联 | `tests/browser/delivery.cjs:47–88,107–132,189–254`、`tests/postgres_m5.rs:76–133` | 复用 M1/M3/M4 样例与假设备摘要；检查失败、重验、两次提升、回退、修订与附录。新路径要加同一业务的真实候选用例，不能删这条。 |
| 内联测试/误报 | `fixed.rs:95–158`、`delivery.rs:160–275`、`simulation.rs:319–末尾`、`workflow.rs:322`、`runner/src/container.rs:249–259` | 正反例留在测试。`device::Failure::Scope`、`runner/src/lib.rs:117` 是越界失败，`codex.rs:23` 是授权时长；CSS 列、`thread::scope`、局部变量 `actual`、`$suite` 和 `private` 包标志都不是 CSV 领域约束。 |

<a id="lines"></a>

### 三、逐文件定位与复查方法

用 `git ls-tree -rz --name-only 7cf57a2 -- src crates fixtures tests infra` 取清单，按 NUL 拆分。对基线 `src/`、`crates/`、`fixtures/`、`tests/`、`infra/` 的跟踪文件（去掉 Markdown、`package-lock.json`）逐行不区分大小写匹配。另读了根清单、Compose、RFC、计划、各阶段说明和跨文件调用。词法命中只能定位样本，不能按次数判断风险；单一路径、工具、保护策略等无 CSV 字样的结构限制见主报告。

扫描 101 个文件；53 个文件共 330 行命中。可在相同快照用 Node.js 正则对每行执行一次 test：

```js
/csv|current_?page|all_?filtered|\bscope\b|scope_ok|privacy_ok|reviewed_scope|private_notes|["'](?:smoke|private|alpha|beta)|\b(?:smoke|a[12])_exit|\ba[12]\b|\bsuite\b|title,status|\bcolumns\b|["']actual["']|export_?filtered|导出|私人|隐私|分页|全部命中|筛选|当前页|标题[与和]|DES-35|PLAN-9|IDEA-12|src\/tasks|sample\.json|["']tasks["']|fixtures\/m1\/|fixture\(['"]m1\//i
```

| 文件 | 行号（从 1 起） | 分类（按文件，混合文件以上表为准） |
|---|---|---|
| [crates/engine/src/delivery.rs](../../../crates/engine/src/delivery.rs) | 2, 22, 73, 74, 84, 85, 133, 134, 135, 136, 143, 150, 151, 153, 179, 180, 181, 182, 196, 200, 222, 229, 258, 259 | 核心类型/门禁（含单测） |
| [crates/engine/src/device.rs](../../../crates/engine/src/device.rs) | 109 | 词形重合（非 CSV 门禁） |
| [crates/engine/src/fixed.rs](../../../crates/engine/src/fixed.rs) | 7, 8, 9, 54, 55, 88, 89, 101, 103, 106, 107, 108, 127, 142, 143, 150 | 核心类型/门禁（含单测） |
| [crates/engine/src/workflow.rs](../../../crates/engine/src/workflow.rs) | 322 | 内联单测 |
| [crates/engine/tests/provider.rs](../../../crates/engine/tests/provider.rs) | 53 | 测试/测试基础设施 |
| [crates/engine/tests/replay.rs](../../../crates/engine/tests/replay.rs) | 8, 9 | 测试/测试基础设施 |
| [crates/engine/tests/sections.rs](../../../crates/engine/tests/sections.rs) | 5, 14, 64 | 测试/测试基础设施 |
| [crates/runner/src/codex.rs](../../../crates/runner/src/codex.rs) | 23 | 词形重合（非 CSV 门禁） |
| [crates/runner/src/container.rs](../../../crates/runner/src/container.rs) | 249, 259 | 内联单测 |
| [crates/runner/src/lib.rs](../../../crates/runner/src/lib.rs) | 117 | 词形重合（非 CSV 门禁） |
| [crates/store/src/delivery/mod.rs](../../../crates/store/src/delivery/mod.rs) | 234, 277, 400, 694 | 存储/契约 |
| [crates/store/src/documents.rs](../../../crates/store/src/documents.rs) | 117 | 存储/契约 |
| [crates/store/src/knowledge.rs](../../../crates/store/src/knowledge.rs) | 492 | 词形重合（非 CSV 门禁） |
| [crates/store/src/model.rs](../../../crates/store/src/model.rs) | 1, 137, 269 | 存储/契约 |
| [crates/store/src/ranking.rs](../../../crates/store/src/ranking.rs) | 147, 149, 150, 153, 160 | 内联单测 |
| [crates/store/src/simulation.rs](../../../crates/store/src/simulation.rs) | 6, 12, 13, 15, 16, 17, 19, 21, 22, 25, 28, 29, 30, 31, 33, 34, 35, 36, 75, 79, 126, 162, 173, 180, 181, 182, 326, 330, 335, 336 | 仅 simulation（含测试） |
| [fixtures/m0/csv-r7.expected.json](../../../fixtures/m0/csv-r7.expected.json) | 5, 10, 15, 18 | 夹具 M0 |
| [fixtures/m0/csv-r7.json](../../../fixtures/m0/csv-r7.json) | 5, 9, 11, 12, 28 | 夹具 M0 |
| [fixtures/m0/csv-r8.expected.json](../../../fixtures/m0/csv-r8.expected.json) | 5, 10, 15, 18, 63, 64, 74, 75 | 夹具 M0 |
| [fixtures/m0/csv-r8.json](../../../fixtures/m0/csv-r8.json) | 5, 9, 11, 12, 24, 31, 38, 45 | 夹具 M0 |
| [fixtures/m1/amend.json](../../../fixtures/m1/amend.json) | 5, 8, 9, 10 | 夹具 M1 |
| [fixtures/m1/design.json](../../../fixtures/m1/design.json) | 5, 6, 7, 9, 10, 11 | 夹具 M1 |
| [fixtures/m1/idea.json](../../../fixtures/m1/idea.json) | 2, 5, 6, 9 | 夹具 M1 |
| [fixtures/m1/inspect-all.json](../../../fixtures/m1/inspect-all.json) | 1 | 夹具 M1 |
| [fixtures/m1/inspect.json](../../../fixtures/m1/inspect.json) | 1 | 夹具 M1 |
| [fixtures/m1/plan-all.json](../../../fixtures/m1/plan-all.json) | 5, 7, 8 | 夹具 M1 |
| [fixtures/m1/plan.json](../../../fixtures/m1/plan.json) | 2, 5, 7, 8 | 夹具 M1 |
| [fixtures/m1/start-all.json](../../../fixtures/m1/start-all.json) | 4, 5, 6 | 夹具 M1 |
| [fixtures/m1/start.json](../../../fixtures/m1/start.json) | 4, 5, 6 | 夹具 M1 |
| [fixtures/m2/queries.json](../../../fixtures/m2/queries.json) | 8, 9 | 夹具 M2 |
| [fixtures/m3/preview.ps1](../../../fixtures/m3/preview.ps1) | 58 | 夹具 M3 |
| [fixtures/m3/propose.json](../../../fixtures/m3/propose.json) | 4, 6, 7, 8 | 夹具 M3 |
| [fixtures/m3/start.json](../../../fixtures/m3/start.json) | 4, 5 | 夹具 M3 |
| [fixtures/m4/formatter.json](../../../fixtures/m4/formatter.json) | 2 | 夹具 M4 |
| [fixtures/m4/reviewer.json](../../../fixtures/m4/reviewer.json) | 2 | 夹具 M4 |
| [fixtures/m5/provider.cjs](../../../fixtures/m5/provider.cjs) | 12, 13, 17, 19, 22, 30, 38, 53, 54, 56, 70, 73, 74, 75, 76, 84 | 夹具 M5 |
| [fixtures/m5/verify.cjs](../../../fixtures/m5/verify.cjs) | 1, 5, 9, 10, 11, 13, 14, 15, 16, 17, 18 | 夹具 M5 |
| [infra/lance/package.json](../../../infra/lance/package.json) | 3 | 词形重合（非 CSV 门禁） |
| [src/web/app.js](../../../src/web/app.js) | 147, 148, 174 | 审批展示 |
| [src/web/style.css](../../../src/web/style.css) | 43, 46, 56 | 词形重合（非 CSV 门禁） |
| [tests/browser/delivery.cjs](../../../tests/browser/delivery.cjs) | 47, 48, 54, 56, 57, 82, 94, 97, 100, 103, 107, 108, 109, 110, 111, 113, 115, 116, 117, 128, 131, 195, 204, 207, 217, 224, 250, 251, 254 | 测试/测试基础设施 |
| [tests/browser/network.cjs](../../../tests/browser/network.cjs) | 12, 14, 17 | 测试/测试基础设施 |
| [tests/browser/package.json](../../../tests/browser/package.json) | 3 | 测试/测试基础设施 |
| [tests/browser/peer.cjs](../../../tests/browser/peer.cjs) | 39, 40 | 测试/测试基础设施 |
| [tests/browser/review.cjs](../../../tests/browser/review.cjs) | 19, 56, 92, 119, 121, 129, 165, 175, 219, 228, 235, 236, 239, 247 | 测试/测试基础设施 |
| [tests/cli.rs](../../../tests/cli.rs) | 7, 8, 45, 73, 75, 76, 115, 173, 182, 201 | 测试/测试基础设施 |
| [tests/postgres/advance.spec](../../../tests/postgres/advance.spec) | 23, 24, 25, 26, 31, 44, 48, 52, 53, 61, 65, 69, 73 | 测试/测试基础设施 |
| [tests/postgres/check.ps1](../../../tests/postgres/check.ps1) | 150, 152, 157, 158 | 测试/测试基础设施 |
| [tests/postgres_m1.rs](../../../tests/postgres_m1.rs) | 6, 7, 20, 21, 23, 29, 30, 53, 62, 75, 81, 86, 134, 150, 197, 224, 229, 237, 263, 266, 275, 279, 363, 368, 386, 412, 458, 508, 570, 585, 595 | 测试/测试基础设施 |
| [tests/postgres_m2.rs](../../../tests/postgres_m2.rs) | 37, 41, 43, 44, 53, 116, 253, 416, 454, 589, 620, 628, 650, 671, 742 | 测试/测试基础设施 |
| [tests/postgres_m4.rs](../../../tests/postgres_m4.rs) | 230, 233, 236, 266, 357, 475 | 测试/测试基础设施 |
| [tests/postgres_m5.rs](../../../tests/postgres_m5.rs) | 80, 114 | 测试/测试基础设施 |
| [tests/support/mod.rs](../../../tests/support/mod.rs) | 7, 8, 9, 10, 130 | 测试/测试基础设施 |

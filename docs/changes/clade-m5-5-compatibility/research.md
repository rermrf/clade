# 调研 · M5.5.6 后真实项目接入与自举兼容性审计

2026-12-31 · `62ca0ce74730c6448dd3e7a398d3846b964cd7e2` · Clade 0.1.0，存储 v11。待定决策：是否可以按现有接口直接进入 M5.5.7，并把真实仓库接入留到 M5.5.8？

## 结论

**建议继续暂缓 M5.5.7，先补执行链和许可的兼容性。** 现有 .1–.6 的隔离验收仍然成立，但不能从本仓库的一张新工作单得到真实 ChangeSet。即使提供真实模型、GitHub App 和全部凭据，以下阻塞也不会消失。无需转换 Git 仓库、改写历史或预写 `doctor`。

| 问题 | 结论与性质 | 建议最迟解决点 |
|---|---|---|
| 原生 Git | 本仓是 SHA-1。类型允许，编辑、重建和生成提交不允许；发布证明还把原生 OID 当成证据摘要。前者是**显式限制**，后者是**已复现的契约冲突**。E1–E4 | .7 前贯通 B→T/D→H→证据；.7 的 M 沿用同一算法 |
| 多语言 | Profile 能描述 Go/TS，不会生成执行器。编辑和自测均固定 Node，失败语义也固定。**设计限制**。E5–E6 | .7 前确定处理器边界并跑通非 Node 样例；.7-A4 做 Go/TS 实编译交付 |
| 真实 Agent | 有多轮输入账本、批量写和一次封存；尚未贯通按需读代码、测试诊断回传、迭代和确认 Diff。**能力缺口**。E7–E10 | .7 前补协议和离线闭环；.8-A2 才验证真实推理 |
| 合并许可 | **已确认恢复缺陷**：许可签发但零发送，自然过期后即使其余事实有效，也不能为同一候选重签并继续。E11–E12 | .7 前先分离许可与发送；.7-A1 接入合并、查证和合并后再确认 |
| GitHub | 已有出站协议客户端、回查和验签；仓内没有配套的真实新网关或通用 CI 签发实现。**后续实现 + 外部待验**。E13–E14 | .7 前定接口与本地解耦；.7 验交付协议；.8 真实送审前落实服务与授权 |
| 自举 | 除 OID 外，登记大小、隐藏路径、最小输入窗口、执行来源域各自都足以阻断。宿主能编译不等于设备能跑 Cargo。**实测不兼容**。E2、E6、E8、E15 | .7 前用本仓原生对象做非目标预检；.8 冻结届时的 B，独立验 L0/L1/L2 |

本文只补[原调研](../clade-m5-5/research.md)到 `62ca0ce` 的差距，以[规格 §3–8](../clade-m5-5/spec.md)和[唯一实施计划](../clade-m5-5/plan.md)为判据，不改阶段状态。

下文沿用规格记号：B 基线提交，T 候选树，D 规范差异摘要，H 单父候选提交，N 为 PR 号，Q 为提案摘要，M 为合并提交，K 为构建标识，A 为制品，P 为已验收前驱。E 编号仅属于本审计。**实测**指本轮本机复现；**源码**指静态路径；**既有验收**指仓库记录、非本轮重跑；**建议/风险**不表示已经实现或已获授权。

## 最小验证与证据边界

目标是逐门证伪：同一 B 的 Git 对象必须逐字节一致；同一可用小树只切换工具或来源；同一有效候选只让发送窗口到期。上游不通过时直接调用下游纯函数或隔离约束，**不把分段探针拼成端到端成功**。

- Windows，Git `2.55.0.windows.3`，Rust/Cargo `1.91.1`，Node `24.10.0`。开始时 `git status --short --branch --untracked-files=all` 仅 `main...origin/main`，暂存和工作树差异为空。只检查本地对象，未核对远端。输入固定为 `62ca0ce`，不含本报告、工作树换行转换或 `target/`。
- 仓外临时探针用 `cargo build --locked --offline -p clade -p clade-runner --message-format=json` 定位本次构建的库；`rustc --edition=2024` 调用原 engine，按路径引入原 checkout、worktree、发布 git 模块，抽取原严格解码、Authority 校验及契约测试 Witness。外围只提供测试错误映射、临时目录和样本；未替换被测算法。Git 对照只计算原生哈希，SHA-256 正控只写临时裸缓存对象，不推进任何 ref。
- 本地 Kiri 管道，缓存 PostgreSQL 17.12、Node 镜像，`--pull=never --network=none --rm`，无端口、无宿主目录挂载；SQL 仅 Unix socket、临时数据目录。未调用真实模型、托管、CI、外部文档站点或部署服务，未使用真实身份。未跑浏览器、双引擎或全量 G/V/P；本轮为自审，无独立审查。

## 一、Git：在原生仓库上，哪一层先失败？

**E1 · 原生身份与对照（实测 + 源码）。** `git rev-parse --show-object-format` 为 `sha1`；`git rev-parse '62ca0ce^{tree}'` 为 `275456bdc9e6f093e337d7d1a5a84bb60b763f71`。把 `git cat-file commit 62ca0ce` 的 442 个原始字节直接送入 `git hash-object --no-filters -t commit --stdin`，等于完整 B。[GitOid::valid](../../../crates/engine/src/project/evidence.rs#L12) 与 [device::oid](../../../crates/engine/src/device.rs#L113) 校验算法对应的 40/64 位小写十六进制；[Authority::validate](../../../crates/store/src/project/work/scope.rs#L70) 另验 B 与基线树同算法、不同且非零；[目标验证](../../../crates/engine/src/project/approval.rs#L151) 要求 H/T 同算法。实测 `B.valid()` 和树均为真。将[旧授权样例](../../../fixtures/m5-5/authority.json)仅替换 B 和树，2,112 字节的**无编辑器**记录通过结构与授权字段校验，不代表授予编辑能力。

正反对照使用非业务新增 `audit.txt`，内容为九字节 `synthetic`，无换行。保留原树所有条目，在 `compose.yaml` 前按 Git 排序插入 `100644 audit.txt`、NUL 和原生 20 字节 blob ID。沿 [Material::materialize](../../../crates/store/src/project/work/publication/git.rs#L145) 消息格式，以 `started_ms=1710000000000`、`reference=SHA256("ref")`、`intent=SHA256("intent")` 组装单父原始提交。Git 对 blob/tree/commit 分别 `hash-object --no-filters -t <类型> --stdin`（无 `-w`），得到预期 T `b2e21d3ba857f1687c2a81279bddada4b6fe3f7b`、H `3e82242191d53264bba528b449eaa9c67b02bc6c`。这是原生 Git 能表示的**对照值**，不是 Clade 生成的提交或已签候选。

**E2 · 完整基线登记（实测）。** `git ls-tree -rz 62ca0ce` 读全路径、模式和 OID；按 OID 用 `git cat-file --batch` 按长度取原始字节，核对类型、UTF-8 往返、NUL，再按路径排序。不能以工作区大小或仅将授权写文件相加代替完整树。

| 约束与来源 | 本仓观测 | 判定 |
|---|---|---|
| [candidate::tree / portable / paths](../../../crates/engine/src/project/candidate.rs#L137)：1–1,024 文件、每个 ≤1 MiB；[checkout](../../../crates/runner/src/candidate/checkout.rs#L164) 要求 `100644 blob` | 201 文件合计 1,970,811 字节，全为 `100644`、UTF-8 无 NUL；最大 `docs/changes/clade-m5-5/plan.md` 95,952 字节 | 数量、模式和单文件通过。8 MiB 是改动新内容上限，不是登记上限 |
| 同上及 [valid_path](../../../crates/engine/src/fixed.rs#L9)：可移植 ASCII、拒绝点开头组件和别名碰撞 | 189 条通过；`.agents/` 下 11 条与 `.gitignore` 被拒。完整 `tree` → `unsafe_path`，仅作定位时其余 189 条建树通过 | 不通过。删去 12 条会改变基线树，不能作为接入方案 |
| [008.sql](../../../crates/store/migrations/008.sql#L3) `work_authorities.record` 与 [strict](../../../crates/store/src/project.rs#L35) 均限 1,048,576 字节 | 紧凑 `editor={commit,files,model_image}` 已 2,058,744 字节；加样例授权、真实 B/树、`Cargo.lock` 原文、[reader](../../../fixtures/m5-5/reader.json)（换 [editor-cap](../../../fixtures/m5-5/editor-cap.json)、清空 optional）、64 个 `0` 的合成镜像字段，共 2,151,538 字节 | `from_record` → `invalid_authority`。v11 隔离 SQL 等长 ASCII 负载命中 `23514 work_authorities_record_check`，恰好 1 MiB 能入表（仅长度对照）。不能只调 CLI 限额 |

**E3 · 独立穿透下游（实测 + 源码）。** 实际登记已经失败；以下逐层注入相同 B，避免把所有错误归因于 SQL。

| 边界 | 决定行为的代码 | 结果 |
|---|---|---|
| 校验和设备检出 | [candidate::oid、tree_from_blobs、EditPlan::verify](../../../crates/engine/src/project/candidate.rs#L180) 固定 SHA-256；[Snapshot::prepare](../../../crates/runner/src/candidate/checkout.rs#L131) 重算 commit，且把 `ls-tree` 的 blob 标成 Sha256 | 同一 B 原文被算成 `7aec0bf5…ce8020a`。使用预期 Node 组件排除工具干扰，`verify`、真实仓目录上的 `prepare` 都报 `baseline_mismatch`；只给原生 README blob 则 `invalid_blob` |
| T、D 与 ChangeSet | [difference](../../../crates/engine/src/project/candidate.rs#L340) 先 apply/verify，再算全树与前后元数据；[Snapshot::build、adopt、verify_change](../../../crates/store/src/project/work/context/candidate.rs#L26) 重建并比对 record/reference | `difference` 同报 `baseline_mismatch`。故不能封存或再验证原生候选；不是 [010.sql](../../../crates/store/migrations/010.sql#L13) 中 64 位 ChangeSet **引用**拒绝了 SHA-1 |
| H 与 Diff | [git.rs:116–231](../../../crates/store/src/project/work/publication/git.rs#L116) `key` 对 OID.value 用 `sha256`，`Repo::object` 调固定 `oid`，初始化 `--object-format=sha256`，新增文件的 raw diff 旧 ID 固定 64 个零 | 直接以真实 B、对照 T 进入 `materialize`，首个 `key(base)` 即 `CorruptData`，未建仓。另用只含 `lock` 的合成 SHA-256 小树、有效作者/提交者及相同新增，`difference` 和 `materialize` 成功，H `15b2fcc7…62a948`，`recover=true` 回读一致 |

**E4 · 证据与网关不是同一种限制（实测 + 源码）。** [State::inputs](../../../crates/store/src/project/work/publication/proof.rs#L27) 把 H.value、T.value 裸字符串与 ChangeSet、D、review 摘要混入 `materials`；[Verification::verify](../../../crates/engine/src/project/evidence.rs#L183) 要求 `materials` 和 `previous_evidence` 每项均为 SHA-256。用[契约测试 Witness](../../../crates/engine/tests/contracts.rs#L92) 的 Go 样本，真实 B + 原材料通过；只换成原生树字符串并同步期望、重算测试见证 → `invalid_materials`；换为 `digest("git_material", {kind:"tree",oid:原生树})` → 通过。仅验证材料类型，不是一次 CI 签发。若只修 Git，候选和 PR 证明仍过不了。

[Remote::current/receipt](../../../crates/store/src/project/work/publication/provider.rs#L183) 是对照冻结对象逐项比较，不另限 OID 为 64 位；**仓内托管替身** [publication-service.cjs:14–41](../../../tests/browser/publication-service.cjs#L14) 和[造仓器](../../../tests/browser/candidate-repo.cjs#L10) 则固定 SHA-256。真实网关和目标仓的格式支持未核实，不能据此推断 GitHub 只接受或一定接受某算法。`clade/<reference>` 的 64 位后缀标识 ChangeSet，不能跟随 Git 改成 40 位。

**最小兼容方案。** 管理员从可信源锁定 `repo_id + 对象格式 + B + base_tree`，所有 Git 对象统一传 `GitOid{algorithm,value}`，按原生算法对 Git 头和原始载荷计算、按 20/32 字节组树；拒绝混用、错误长度和缓存格式漂移。裸仓按 B 初始化，回查格式，新增零 ID 按相应宽度，Git 独立逐项比对。`blob_oid` 与裸内容 `sha256` 同时保留；D、对象引用、清单、锁、镜像、签名和日志沿用[规范 SHA-256](../../../crates/engine/src/project/canonical.rs#L66)。新材料规范按角色、对象类型和带算法 OID 做域分离摘要，签入双方明确选择的版本，`subject_facts` 保留完整对象关联；不能放宽通用摘要校验或静默重算老证据。

实现可优先评估直接声明已锁定的 `sha1 0.11.0`（[Cargo.lock](../../../Cargo.lock#L2349)，`cargo tree --locked --offline -i sha1` 证实当前只是传递依赖；本地包清单 `MIT OR Apache-2.0`，Rust ≥1.85），仅用于 Git 互操作，需维护 engine 直接依赖及两套金样。替代是由受信 Git plumbing 计算并独立核验，少一个直接依赖但让纯计算依赖外部进程。两者均不得把 SHA-1 用作 Clade 证据摘要，亦不改写用户历史。

## 二、多语言：能登记不等于能执行

**E5 · 契约正控与执行负控（实测）。** [ProjectProfile、Toolchain、Handler](../../../crates/engine/src/project/profile.rs#L60) 已有仓库、读写规则、镜像、锁、组件版本/摘要、阶段、参数模式和预算；[validate_profile](../../../crates/engine/src/project/profile.rs#L240) 限制为管理员允许集的子集，[RegisteredCheck](../../../crates/engine/src/project/acceptance.rs#L76) 与验收契约限制阶段、超时和结果类型。直接对[向量](../../../fixtures/m5-5/contracts/vectors.json)运行 `validate_spec`，Go、TypeScript 均通过。在 E3 已通过的小树上只换为两个向量各自的 `tools`，或分别换为合成 `cargo-test-v1`、`go-test-v1`、`typescript-test-v1` 搭配原编辑器，都得到 `baseline_mismatch`。这不是缺一个配置文件。

| 固定点 | 现状及影响 |
|---|---|
| [candidate.rs:15–19、243–248、310–314](../../../crates/engine/src/project/candidate.rs#L243)、[设备提示](../../../crates/engine/src/device/context.rs#L169) | 组件必须精确为 `[node-test-v1, structured-edit-v1]`，`component` 摘要来自 ID 文本；提示写死测试 ID。改提示不能改变宿主能力 |
| [main.rs:46–72](../../../crates/runner/src/main.rs#L46)、[Session::execute/collect](../../../crates/runner/src/candidate.rs#L57)、[Snapshot::edit](../../../crates/runner/src/candidate/checkout.rs#L218)、[begin_upload](../../../crates/store/src/project/work/context/candidate.rs#L89) | 按模型字符串分流，固定 `node /opt/clade/session.cjs` 和 `node --test`；设备和服务端都验 `TEST`。仅改 runner 会被服务端或重建拒绝。旧 [once/supervise](../../../crates/runner/src/lib.rs#L223) 的 Codex/Prettier 是另一协议 |
| [publication_state](../../../crates/store/src/project/work/publication.rs#L264)、[测试配置](../../../tests/support/work/publication.rs#L2) | 封存后另要求 `materialize/checker/review` 固定组件，Candidate 和 PR 均是 `checker + fixed + 空参数`。测试配置另造 `exact-title`；[检查替身](../../../tests/browser/publication-service.cjs#L74) 运行固定 Node 检查。自测通用化不会自动带来可信检查 |

**E6 · 失败不是布尔值（实测 + 源码）。** 宿主独立无依赖临时样本，Rust 和 Node 各断言 `1 == 2`，`cargo test --offline --locked` 退出 **101**，`node --test` 退出 **1**。现有 [execute:72–109](../../../crates/runner/src/candidate.rs#L72) 只接受 0/1，其他码报 `executor_failed`；[begin_upload](../../../crates/store/src/project/work/context/candidate.rs#L98) 也拒绝大于 1。换 argv 后 Cargo 失败会丢失业务诊断。现有 [Container::isolated](../../../crates/runner/src/container.rs#L131) 非 root、无网络、只读根和快照、1 CPU/768 MiB/96 进程、`/tmp` 64 MiB、独立存活上限 25s，runner 单步 20s、stdout 512 KiB。不能假定现有资源可完成 Rust 冷编译；也不能把宿主缓存或宿主运行时间当设备证明。

**建议**：复用登记链，不做任意命令解释器。分别登记模型适配、自测与独立验证/构建处理器；服务端按 `注册策略 ∩ profile ∩ 签署范围 ∩ 当前权限` 生成不可变执行说明，绑定 `stage + component(id,version,digest) + 参数枚举 + 镜像 + target + 锁摘要 + 限额`，必需检查不能被子集裁掉。轮询匹配精确能力，宿主固定表映射到可执行文件和 argv；模型仅选获准 ID，不能指定命令、自由参数、环境、下载源、挂载或网络。未知/错版本显式拒绝，不回落 Node。新处理器摘要绑定受控实现，不只哈希名字。

| 处理器建议（非现有命令入口） | 固定动作示例 | 必需的受控输入与输出 |
|---|---|---|
| Rust | `cargo test --locked --offline -p clade --test cli`；独立端另跑批准的 workspace 回归 | 固定 Rust/Cargo、工作区清单、`Cargo.lock`、经核验的离线依赖与编译输入；独立可写 target/scratch，不写源树 |
| Go | `go test -mod=readonly ./...`，独立构建已登记包 | 固定 Go 版本，校验 `go.mod/go.sum` 与预置模块，禁自动取工具链、联网和隐式改锁；缓存与产物隔离 |
| TypeScript | 固定编译器入口和受审配置做 `tsc --noEmit`，另跑固定测试/构建入口 | 固定 Node、编译器和锁定依赖；不执行任意 `package.json` 脚本或运行时安装；静态站产物单独验证 |

**分离三种文件范围**：完整 B 用于重建；受审编译输入可在独立无凭据容器读；模型只读单独批准的片段，写集仍是精确路径。构建脚本、插件、测试代码与输出均不可信。诊断只返回可披露文件的位置、分类、限长脱敏片段及日志摘要，防止通过测试输出泄露仅编译端可读内容。保留真实退出码、信号、超时与资源失败，区分断言、编译与基础设施错误，不能简单把 101 映射成 1。重型检查走独立受审验证器；自测不能签发 EvidenceSet。

## 三、上下文、多轮编辑和恢复

**E7 · 协议能记录多轮，现成两个客户端没有合成一个循环（源码 + 实测）。**

| 真实开发所需动作 | `62ca0ce` 可做与不可做的分界 |
|---|---|
| 按需取源码与知识章节 | [Selection / Operation](../../../crates/engine/src/device/context.rs#L27) 只有 `Section` 与 `Appendix`；探针反序列化 `{kind:"source",path:"src/main.rs"}` 被拒。源码由 [development](../../../crates/store/src/project/work/scope.rs#L279) 一次加入 mandatory。已签章节可按 sid、绝对字节位置和 1–4,096 字节限额续取；[sources](../../../crates/store/src/project/work/context/sources.rs#L108) 核对仓库、修订和可见性，旧附录仅历史定位。检索按已批准路径提名，不授新权 |
| 多轮请求 | [record_turn](../../../crates/store/src/project/work/context/turns.rs#L66) 重建每轮强制输入和同代已发读片，验 `previous` 和完整 wire，串联 consumed。[已有测试](../../../tests/browser/context.cjs#L94) 明确构造第二轮。实际 [context_once](../../../crates/runner/src/context.rs#L119) 只录一轮、至多带一个选读片段即 finish；[编辑端](../../../crates/runner/src/candidate.rs#L130) 直接 `assemble(...,1,...)`、`reads=[]`，不 search/read，也不接续录制器的租约 |
| 新增、修改多个文件 | **可批量执行**。`Snapshot::prepare/edit/collect` 保留路径并全量比较授权快照，拒绝越权、锁文件、链接、额外文件及未变化项；`Edits` 是一次有序完整 UTF-8 文件回复，不是连续补丁。每文件 ≤1 MiB、合计 ≤8 MiB、≤32 个且服从已签预算；单次回复还受 512 KiB 限制 |
| 自测、诊断、再改再测 | 一次模型回复 → 写快照 → `candidate.edited` → 一次自测。[collect:150–181](../../../crates/runner/src/candidate.rs#L150) 用 `(_, exit)` 丢弃测试 stdout，[docker/exec](../../../crates/runner/src/container.rs#L22) 不采集 stderr。退出 1 仍可作为 advisory 进入上传；没有传给模型的失败诊断。[record_edits](../../../crates/store/src/project/work/context/candidate.rs#L69) 每代只接受一次，[process_reader](../../../crates/store/src/project/work/context.rs#L270) 此后拒绝 search/read/turn，不能在失败后重新编辑 |
| 最终 Diff 和封存 | 宿主复扫，`begin → part → seal` 上传 49,152 字节原始块，服务端重算 T/D，事务内复核只封存一次。`verify_change` 返回 `verified_bytes=true, trusted_evidence=false`。没有供 Agent 在 seal 前查看并确认最终 Diff 的操作；[可读补丁](../../../crates/store/src/project/work/publication/git.rs#L238) 是 H 生成后的材料，不能倒算为模型看过 |

**E8 · 窗口下界（实测）。** 首轮按[计划 .8](../clade-m5-5/plan.md#s8)精确五路径，`src/doctor.rs` 在 B 不存在；其余 `src/main.rs` 3,918、`tests/cli.rs` 11,559、`README.md` 12,234、`crates/store/src/lib.rs` 17,635，共 **45,346 字节**。每个写路径必须被读规则覆盖，所有匹配的已有文件都被强制发送，最多 32 个。仅用四项构造 `Part{reference:{source:"baseline",…},text}` 调用 [assemble](../../../crates/engine/src/device/context.rs#L169)，结果 `context_overflow`；单项分别可装入。即使完全不计需求、设计、计划、验收、规则和 JSON 转义，也已比 `WINDOW=65,536−16,384−8,192=40,960` 多 4,386 字节。不能靠减少可选章节或少批一个写路径解决。[sign_reader](../../../crates/store/src/project/work/context/sources.rs#L14) 在签前就组装并检查，非运行后才可能超限。

`src/` 和 `crates/` 下仅 `.rs` 就有 66 个；`Cargo.lock` 单独 82,599 字节。锁必须验证，但不必披露给模型。当前 [checkout](../../../crates/runner/src/candidate/checkout.rs#L175) 只把匹配的 baseline parts 物化给自测，不能同时满足编译输入和最小披露。[Reader::validate](../../../crates/engine/src/device/context.rs#L41) 限 `bytes` v1、1–8 轮；[scope.rs](../../../crates/store/src/project/work/scope.rs#L79) 与 [Limits/reader_usage](../../../crates/store/src/project/work/context.rs#L233) 另限累计正文 65,536 字节、累计 wire 65,536 单位、128 次读、8 次检索，按授权摘要跨代累计。这里的单位是 UTF-8 字节，不是真实模型 token；提升单帧也解决不了重复输入与累计成本。

**E9 · 是否真实推理（实测 + 既有验收）。** [session.cjs](../../../fixtures/m5-5/editor/session.cjs#L1) 断言固定源码片段并延时返回写死的两个文件。[sealed_lab](../../../tests/support/work/candidate.rs#L14) 清空 optional。用本地 Node 镜像 `sha256:baccf1d445c2…`，只读空 `/work`，`node -e` 执行原脚本文本，stdin 给两个 `turn/start`：都含 `module.exports = () => false;` 和 `src/catalog/search.test.cjs`，第二个追加不同要求。两次退出 0、stdout 逐字节相同，均为 `search.cjs`、`search.test.cjs` 和 `node-test-v1`；仅给 `src/example.rs` 退出 1，命中前置断言。只测脚本，不等于跑完 runner。既有 [.5 双引擎验收](../clade-m5-5/plan.md#s5)证明过真实进程、接管与封存，不证明真实 Agent。其他镜像可以提供相同结构化接口，但不能凭镜像名推断发生了推理。

**E10 · 可恢复的是哪一段（源码 + 默认单测）。** [设备时钟](../../../crates/store/src/devices.rs#L16)、[queue_reader/claim/advance/control_reader](../../../crates/store/src/project/work/context/lease.rs#L46) 从激活起固定总截止，取开发到期与预算截止较早者；10–3,600 秒、1–8 次尝试，30 秒租约，约 6 秒心跳，90 秒无有效进展即受限，心跳不算进展。新领取预留首轮，pause/resume/takeover 不刷新额度；`candidate.failed` 转 paused，新实例新 epoch 从 B 开始，不续写旧代块。客户端 [exchange](../../../crates/runner/src/context.rs#L18) 在期限内同 ID 同载荷有界重试，[disclose](../../../crates/store/src/project/work/context.rs#L197) 重验 Fence 和状态，丢失封存回执不重开写权。**不是跨代恢复模型、诊断或脏树**。本轮 runner 默认测试覆盖请求重试、旧线程/轮次拒绝、取消恢复、步骤截止和文件隔离；[断线读回集成用例](../../../crates/runner/src/codex.rs#L351) 为 ignored，未冒充实测。

### 最小复用路径（建议，先用非目标任务）

1. 从旧 [codex.rs](../../../crates/runner/src/codex.rs#L29) 抽取已固定 [0.180.0](../../../infra/runner/Dockerfile#L4) 的 stdio 初始化、帧限制、拒绝提权、线程/轮次核对、中断及 `thread/resume → thread/read`。旧 `execute` 绑定 v1 Grant、单个 `target.*`、固定模型端和一次 `turn/start`，编辑用 `workspace-write`；**不直接复用其权限或把 Fence.instance 当成实际 thread ID**。现有 `approvalPolicy=never` 及拒绝审批请求不能证明任意命令被禁。先独立验证工具白名单；做不到则用无工具、无工作树的真实结构化会话，由宿主解释受限动作；仍无法证明则阻断。
2. 新能力显式协商，不改旧签名。真实域限明确登记的 runner、模型、目的地和数据范围，单独核准推理通道；不得把 [scope 中的 outbound:false](../../../crates/store/src/project/work/scope.rs#L269) 解释成已有出域许可。签署必要资料与可读 B 清单，正文按 `(B,blob_oid,path,range,sha256)` 领取；保留必读覆盖，逐轮记录已发、实际输入、真实 thread/turn 及调用回执的后继事件。选读超限可回收，必读超限拒绝。按实际分词器或已验证上界预占输入、历史、工具、输出和费用；总预算跨重试/接管，不能静默截断。遵守[设备请求 128 KiB](../../../src/web/mod.rs#L262)及[响应 512 KiB](../../../crates/runner/src/lib.rs#L66)，大项分片。
3. 在最终 `edited` **之前**增加可重复的受控 `读 → 编辑草稿 → 测试 ID → 脱敏诊断 → 再编辑 → 再测 → 查看 Diff`。每步绑定前一草稿摘要、有效 Fence、权限和剩余额度，编辑只接受精确路径及预期前像。测试与 Diff 对应同一末版，变更即失效；明确最终确认后才冻结累计净改动和最后 consumed，复用一次 `begin/part/seal`。提交后独立复核不可由 Agent 自查代替。
4. 同实例断线只查已登记的确切 turn；状态不明不重发推理，超时/撤权取消并隔离。长步骤须有可验证进展和独立硬截止；不能只续心跳延寿。确认失败后显式重派，新代仅从 B 和可披露、可校验的记录恢复，不继承旧权限。真实端能否关掉隐式工具、精确计量并关联回执仍待 B2 验证。

## 四、合并许可：过期不等于已经发送

**E11 · 已确认缺陷（源码）。** 假设同一工作单、ChangeSet、B/H/T/D、PR 号 N、提案 Q、独立评审、候选验证、CI 和权限仍有效，只有签后发送窗口自然结束。当前无法重签。它不同于签批前换卡、分支成功后仅重签 PR、开发限定取证或合并后 `post_merge`。

1. [cards::publication_bundle/approval/consume](../../../crates/store/src/project/work/publication/cards.rs#L46) 把目标卡限制为开发截止、申请起 24h、验证及 CI 有效期的最小值，`authorize` 另限最后评审记录后 900s。[drive:529–535](../../../crates/store/src/project/work/publication.rs#L529) 同一事务消费 `effect=merge` 并插入许可，`expires_ms=min(卡截止,末次记录+900000)`，返回 `merge_sent=false`，没有合并请求。`publication.get` 返回的 `historical:true` 也不是发送证明。
2. 新 `merge.request` 即使传对 `previous`，[request_publication](../../../crates/store/src/project/work/publication/cards.rs#L5) 在 `insert_work` 前调用 [unused_trial](../../../crates/store/src/project/work/review.rs#L517)。`publication_key` 取 action、物理仓库、change、head、target、pr_only，**没有卡序号、Q 或期限**。旧 `work_grants` 行存在即 `approval_used`；[008.sql](../../../crates/store/migrations/008.sql#L35) 还唯一约束 `(workspace,digest,effect)` 和 `(workspace,target_key,effect)`。只增加卡序号不够。
3. [011.sql:22–65](../../../crates/store/migrations/011.sql#L22) 的 `merge_permits` 主键仅 `(workspace,reference)`，更新删除均禁止。即使改掉上层检查，新插入仍冲突。[ensure_replaceable](../../../crates/store/src/project/work/publication.rs#L698) 先查**任何**许可，再查未决发送，未过滤过期；显式 `snapshot(previous=Q)` 也无法换代。原有提案上限 32；不能换 Q 绕过一次性授权。[既有浏览器用例](../../../tests/browser/publication.cjs#L169) 只覆盖签发前换 Q、签发后重用拒绝，未证明零发送过期可恢复。

**E12 · 数据库反例（本轮实测）。** 离线容器按顺序事务加载 [001](../../../crates/store/migrations/001.sql)–[011](../../../crates/store/migrations/011.sql) 原迁移（001 后插入非模拟 v1 安装），确认版本 11。构造满足外键的最小工作区、两张不同摘要的 merge 卡、不同评审账号、同一 sealed reference、Q 与证据占位行。第一次评审时刻在插入时取数据库时钟减 899.5 秒，卡另有一小时；按原公式插入 grant 和许可，确认仍有效，等待 `pg_sleep(0.65)` 自然越过期限，不改数据库时钟、不改旧行。第二张卡仅作为下层约束探针，绕开正常申请早已被拒的前置，**不是实际三审或 WebAuthn**。

| 检查 | 实测结果 |
|---|---|
| 到期前有效 → 到期后失效；`publication_intents` 数量 | `true → expired=true`，发送标记 0 |
| 重跑 `unused_trial` 与 `ensure_replaceable` 的存在性查询 | 旧 target 已用 `true`，同 reference 有许可 `true` |
| 第二个审批摘要、同 target 的 grant 和同 reference 的许可分别 `ON CONFLICT DO NOTHING RETURNING` | `grants2=0`、`permits2=0`，保留原许可 1 条 |
| 分别尝试原许可 UPDATE、DELETE | 都是 SQLSTATE `55000`（只追加）；不可变性本身应保留 |

### 兼容恢复建议

**先分离三种身份**：审批序号/摘要只换取一次许可；许可代次只允许一次发送资格消费；业务互斥始终按物理 `(repo,N,H)`，另锁定 B、Q、策略及同候选关联。以增量迁移追加许可代次、终止事实、发送标记及对应查证结果，保留 v11 原行；旧 `work_grants` 不删除，新版以专用许可账本或按审批代次的消费键替代历史 target 的永久占用，另设不可绕过的业务互斥和单成功约束。不能只删唯一索引、给 ref 加随机数或仅在查询过滤过期。`publication_intents` 现仅 CI 允许非零 round，合并不要借用它伪造重试轮次。

| 事实状态（.7 的建议判据） | 允许的下一步 | 绝不允许 |
|---|---|---|
| **未发送**：权威账本确认无该业务键发送标记，无旧写端在途 | 有效许可仍须重验；仅自然到期则锁内终止旧代，核对当前 B/H/T/D/N/Q、权限、保护、检查和评审；同 Q 仍有效可沿用事实，另走三审、新挑战、新签署、新许可。事实变更按范围重新取证或换候选 | 延展旧过期时间、重复消费旧签名、仅凭客户端称没发送 |
| **可能已发送**：发送标记已提交，即使在真正出网前崩溃，或超时、404、无回执、矛盾 | 只按原意图以只读身份 `check`；未明冻结同目标、换代和新写。迟到事实留档，不恢复已撤资格 | 再 POST/PUT、以超时推断未执行、换 Q 或许可来重发 |
| **已确认成功** | 核实原意图、合并者、实际 M、双亲 `[B,H]`、树 T；不符保留事实并冻结。只有资格自然过期且 M 仍合格才走只读 `post_merge` 重审后续资格 | 重合并、复用 open PR 门、重置预发布次数 |
| **已确认未执行** | 只接受受信端对确切意图给出的终局、不可迟到生效证明，封死旧意图。业务键不变；政策允许才凭新审批、新许可和唯一后继意图再尝试，否则冻结 | 把查无记录、PR 仍 open、断线或一般失败当终局；重放原意图 |

执行按[规格 §6.2](../clade-m5-5/spec.md#delivery)：工作区→业务目标→许可/意图锁序；事务外回查，重入锁内读数据库时钟、复验撤销/代次与观察，原子消费许可并提交唯一 `possibly_sent` 标记，提交后才出站。过期换代与发送竞争只能一胜；不确定按已标记处理。v11 无新合并发送器，但迁移仍须盘点旧分发器、外部记录及未决键；不能把历史许可一律转成有效或未发送。缺可证明的关闭机制就保持冻结。

## 五、真实 GitHub：协议、测试端和实际服务

**E13 · 本轮 CLI 反例与代码扫描。** 用只含 `Path/SystemRoot` 的子进程，`clade publish -` 输入 `{op,order:"audit",reference:64位样例摘要}`，按动作补合成 approval。[src/online.rs:51](../../../src/online.rs#L51) 先严格解析再连接；`materialize/verify/publish_ref/create_pr/ci/authorize/check` 均到 `invalid_configuration`，`merge/post_merge/not_applied/build` 均 `invalid_input`，退出 2。未配置数据库，没有出站。与 [Op 枚举](../../../crates/store/src/project/work/publication.rs#L30) 一致，只证明命令边界。检索 `src`、`crates`、`infra`、`tests`、`fixtures` 的 `v1/installations`、`clade/verify-v2`、`snapshot/`、`api.github.com` 及服务入口，区分如下：

| 层 | 实有证据 | 尚缺的实现或集成 |
|---|---|---|
| .6 发布协议客户端 | [Remote::connect/call/send](../../../crates/store/src/project/work/publication/provider.rs#L68)：fixture 走两个回环端口，lab 走 HTTPS 网关与 `checks.` 子域；路径 `/v1/installations/{id}/repositories/{id}`，分角色指纹、禁重定向、读回验意图和快照，拒 Link、响应 ≤2 MiB。只有 `publish_ref` 携提交原文和改动文件 | 不是 GitHub REST 服务器。必须提供或接入兼容服务，网关按真实 B 验原生 H/T/D、受控创建新 ref/PR、持久化幂等及回执，完整聚合分页、已关 PR、文件、检查与评审，证明不可绕过的 B 和确切 H 条件。单次 GET 再写、一个 `base_guard=true` 均不足 |
| 检查与证明消费者 | [proof.rs](../../../crates/store/src/project/work/publication/proof.rs#L65) 验 HMAC、请求、主体、逐文件 review、日志、EvidenceSet；[provider.rs:325–368](../../../crates/store/src/project/work/publication/provider.rs#L325) 重算 Q，核 `clade/verify-v2` 的 App、ID、head、证明和随后独立 review。现有 [recover](../../../crates/store/src/project/work/publication.rs#L582) 有 ref/PR/CI 只查证路径 | 须有隔离的候选验证、独立只读复核及 PR CI 生产者。由受控只读通道取确切 H、冻结套件和材料，干净环境重建并执行、记录原始结果与可查日志；签发密钥不进被测进程。CI 另凭检查写权限关联 Q、真实 check ID 与证明，不以设备自测/通知替代 |
| 隔离测试端 | [publication-service.cjs](../../../tests/browser/publication-service.cjs#L27) 本地裸 Git + `Map`、固定两个路径、`exact-title`、文件模拟的 check、PR 42 和控制消息生成评审；[sealed_to_merge_permit](../../../tests/support/work/publication.rs#L35) 断言 1 张许可、0 条交付意图、0 条附录 | 有真实 Git/隔离子进程，不是实际安装、持久化网关、独立真人或生产级 CI；已有验收不能证明真实权限、回执及生命周期 |
| 旧 M5 | [delivery/provider.rs:137–355](../../../crates/store/src/delivery/provider.rs#L137) 有 GitHub REST 读、合并及确认客户端，但校验单路径、`clade/verify-v1`；[/github](../../../src/web/mod.rs#L58) 走 [旧 delivery 策略](../../../crates/store/src/delivery/mod.rs#L146) | 不是新版多文件 App 网关/合并器。需按不可变绑定路由新版 webhook，验签去重后仅触发回查；旧、新登记受 [exclusive_publication](../../../crates/store/migrations/011.sql#L8) 互斥，不可用旧写端补新版缺口 |

**E14 · 隐含的 L1→L2 依赖倒置（源码 + E13 边界）。** [规格 §3.2](../clade-m5-5/spec.md#L110) 允许本地真实 L1 不登记远端。当前 `publication_state` 却在任何 `materialize/review/verify` 前先拒 `live`、取 `publication_binding`（缺失 `publication_disabled`）、核固定 Candidate/PR 处理器；[drive](../../../crates/store/src/project/work/publication.rs#L492) 在本地 materialize 分支前也构造 Remote。这不等于本地建 Git 对象会发 HTTP，但意味着当前入口不能在无远端绑定的真实域取得 H。建议拆为以 grant、B、ChangeSet、受信本地服务为键的本地取证，和自送审起追加的出站绑定。后补绑定必须核实同仓同 B/H、同主体与冻结策略；不能迁移 fixture/lab 证据或补假安装 ID。

**代码与环境分界**：本仓未发现能直接提供上述新协议的真实服务，不等于组织外部一定没有。若已有独立受审、满足同一契约的服务，优先联调而非重写。可仅由外部提供的是 B1/B2 的真实身份、受信副本、推理授权/费用、B3 的隔离仓库、受限 App 安装与分支权限、DNS/TLS、webhook 投递和独立评审者，B4 的受信检查身份、分支保护及核对权限，B5/B6 的隔离构建/制品/目标、时钟、回退前驱与签署人。服务本身、材料通道、受控签发、条件写保障及查证不能靠填写这些值产生。若目标无法保证原子基线条件，或无法证明检查来源，阻断自动合并和 L2，不降级为普通写。

## 六、真实自举：从一张空白单检查可达性

**E15 · 来源域和本机对照（实测 + 源码）。** 用 E3 合法小树、同一个编辑 reader 及匹配的合成锁，单独切换 `Authority.origin`：`fixture`、`lab` 通过 `Authority::validate`，`live` 得 `invalid_reader`。这是授权字段测试，不是登记或真实认证。普通非模拟安装并不等于真实来源：[registry_at](../../../crates/store/src/project/contracts.rs#L99) 对 live 另排除 simulation 与 `delivery-lab` 构建；[candidate_once](../../../crates/runner/src/candidate.rs#L255) 和 `context_once` 还检查 fixture/lab。不能靠设置 `production`、更换镜像或改标签绕过。

| 从零需要的条件 | 当前能到哪里 |
|---|---|
| 可信本地源、管理员策略、工作区角色、设备与流程；建立需求/设计，`registry.current → profile.put → acceptance.put → 绑定计划` | [项目入口](../../../crates/store/src/project.rs#L99)与[测试搭建](../../../tests/support/work.rs#L75)有相应路径。注册表、基线权限由管理员独立配置，不是项目自授权；[propose_work](../../../crates/store/src/project/work.rs#L81) 不要求已有目标 PR，缺绑定、流程、范围或身份不能开工 |
| `work.propose`、重算范围、三审和 WebAuthn、入队 | 对当前 B，完整授权先超限；隔离考察其他条件时，真实域 reader 仍不合法；改用试验域又会遇到原生 OID、路径和窗口限制（E1–E3、E8）。[签批激活](../../../crates/store/src/project/work/review.rs#L486) 只在有 reader 时排队，旧无 reader 单即使签过也不是编辑单 |
| 领取、开发、诊断、封存 | 需精确设备/池/平台、镜像、预算和有效代次。现成夹具依赖 `catalog`、固定 CJS 源码和测试、合成回复及授权样本；真实 Rust 输入无法替入。[work.trial](../../../crates/store/src/project/work.rs#L176) 仅 fixture 且拒 editor，不能代替新链。**当前不能从空白单走到真实 ChangeSet** |
| 封存后验证与送审 | 即便手工假设已有 T/D，也缺无托管绑定的真实本地 H 路径、独立 Rust 复核与签发；真实外发另缺 B3/B4。送审不是封存前置，更不能预造一个 H/PR 反向填单 |

本轮在根目录 `cargo test --workspace --locked --offline --quiet`：**73 通过、0 失败、15 ignored**（默认特性；不包括未启用特性下的其他套件）。`cargo run --quiet --offline --locked -p clade` 输出 `clade 0.1.0` / 0；追加 `-- doctor` 返回 `usage` / 2。直接调用产物复核 stdout 为空，stderr 为 `{"error":"usage","schema":"clade.replay.v1"}`，符合[当前 CLI](../../../src/main.rs#L95)未实现该命令的状态。仅证明宿主已有缓存下可构建、默认测试和失败基线，不证明设备执行、独立黑盒 D1–D5 或 L0。未编写目标实现、辅助代码或补丁。

**最小基线方案**：新授权引用受信、只读、按仓库分区的 B 对象快照和有界索引，不再在一条 JSON 中重复 commit、全正文与锁原文。可复用受控本地 Git 对象库加保留引用；登记核对来源、原始 commit/tree、每项模式/路径/blob/长度/内容 SHA-256、锁及清单摘要，重建按 B 叠加净改动。明确配额、备份及引用保留，缺对象就停。将「可原样保留」与「可检出/可读/可写」分开：`.agents/**`、`.gitignore` 以经核验的不变条目参与 T，默认不暴露给模型、不当作指令、不授权修改；不放开 `.git`、链接、子模块、设备名、别名冲突或特殊模式。设备也需区分保留清单与可导出路径，不能继续把全树交给写路径过滤器。新路径仍精确授权，未经审批不得扩大读集或编译输入。

## 选择、阶段依赖与建议验收

| 同一输入：原生 B、非目标多文件任务、同候选零发送过期 | 适用条件及代价 | 能否作为下一步 |
|---|---|---|
| 保持现状，继续小型 SHA-256 + Node 替身 | 低成本回归已有链；不覆盖原生树、真实迭代或过期恢复 | 仅作旧版正控，不作为 .7 通用性依据（E1–E12） |
| 只加 40 位校验、放大 JSON/窗口、替换测试 argv | 涉及改动看似少，但仍算错树、泄露过量输入、无法处理诊断且永久占用合并键 | 不采纳；不允许转换历史、开放 Shell 或削弱证据（E2–E8、E11） |
| 版本化扩展现有登记、对象、处理器、会话、许可边界 | 中等以上投入，需迁移和双版本回归；复用现有审批、Fence、校验与封存，按门逐项验 | **推荐**。若已有满足契约的受审网关/验证器，改做适配及验收；若 App Server 不能可靠禁用任意工具，改用受限结构化多轮或停止，不放宽门禁 |

下表是对[原计划 .7](../clade-m5-5/plan.md#s7)和[.8](../clade-m5-5/plan.md#s8)的**准入建议**，不是新增实施计划。前置指先用本地、非目标任务验证通用路径，不等于要求 .7 前拿到真实外部授权。G1–G5 是本表局部编号。

| 门 / 最迟阶段 | 正向验收 | 反例、必须保留的观测 | 依赖 |
|---|---|---|---|
| G1 · .7 前：原生 OID、基线与证据 | 原生 `62ca0ce` 和 SHA-256 对照各做新增＋修改；完整登记、撤掉设备目录后重建 B/T/D/H，Git 对照全路径、模式、父、tree、raw diff、恢复 H；两种算法均通过候选/PR 材料验证 | 混算法、截短、新增文件零 OID 长度错误、对象缺失、锁漂移、隐藏条目丢失或可写均失败；内部摘要始终 64 位；旧金样不变 | E1–E4 |
| G2 · .7 前：受控执行与窗口 | 非目标 Rust 样例走登记→自测→独立复核；本仓按首轮五路径**只做容量和范围预检**，证明四文件可按需读、编译输入另授；小型 Node 旧链保留 | 伪造 ID/摘要、自由参数、越权路径、恶意构建读写、无缓存、超预算、泄密诊断均拒绝或隔离；实测退出 101 与超时分流 | G1、E5–E8 |
| G3 · .7 前：多轮协议、本地真实域入口 | 非目标合成对端驱动 `读章/源码→新增+修改→失败→诊断→再改→通过→看 Diff→确认→唯一封存`；验证断线同轮核对、新代从 B 重建、离线独立 H 不要求远端 ID。合成证据始终留在试验域 | 录制一轮不算通过；旧 Fence、越域读取、过时 Diff、超时、未知 turn、撤权、丢 ACK、重复 seal 均有断言；检查累计用量和外发次数 | G1–G2、E7–E10、E14–E15 |
| G4 · .7 前：许可生命周期 | 同 Q 其余事实有效、旧许可自然过期且无标记，新卡独立三审和签名，只一张有效后继；失效 Q 按规则重验换代 | 并发换卡/发送、旧签名、已有未决、迟到回执、无终局证明不能再写；v11 已签/已过期样本迁移、回滚和重入，保留原审批链 | 可独立于 G1–G3，E11–E12 |
| G5 · .7 前：固定接口；.7-A1：消费 | 明确本地/外发绑定、证据材料和真实服务职责；隔离网关验证条件合并、双亲 M、按 K 取 A，过 24h 只读 `post_merge` 后仍只写一次 | B/H 竞争、漏页、错 App、撤评、错误父/树、标记后崩溃及四态查证；网关不提供原子条件则拒绝 | 接口可先定；消费依赖 G1、G4、E13–E14 |
| .7-A2–A4：通用交付 | `operation.v2/receipt.v2`、AsBuilt 多路径回写，旧/新 CSV 对照，Go HTTP、TS 静态站真实编译、不同检查、安装、提升和回退 | 预演危险、实装错字节、附录失败、前态漂移、A 套件代 P、回退后路径权限；旧 v5、G/V/P 仍须通过 | G1–G5，真实托管可留待 .8 |
| .8-A1/A2：L0 与 L1 | 冻结届时工具和无目标实现的 B，独立黑盒先失败，完成 L0；B1/B2 就绪后真实审批、真实 Codex 按当轮精确写集开发，独立从 H 验 D1–D5 候选段及回归 | 禁止预写、固定回复、直接 Submit、自测替代独立签发、缺调用关联。无 B3 不应阻断纯本地 L1 | .7 完成并冻结，G3 真实适配先通过非目标验证 |
| .8-A3/A4：L2 | B3–B4 落实真实网关、App、CI 和独立评审，核同一 H 的 N/Q/M；B5–B6 落实构建、隔离目标和回退；两轮同链 P→A→P，重读实物与附录 | 缺任一权限或可核验证据只报告真实前缀。第二轮换 B/授权后仍须验证 P 的历史与回退资格，禁止把第一轮证据借给第二轮 | 同链 L1；逐动作核[计划 B1–B6](../clade-m5-5/plan.md#L442) |

**兼容与回退**：新记录显式选版本，老 authority、SHA-256 小树、只读 SHA-1 单、旧设备与既有签名按原版解释，不就地补签、不自动升级授权。新登记、部署切换前停写备份并核对活跃租约、在途意图、对象保留与原适配器；切换失败先关新写，原意图只回查。存储变化按 v11 增量迁移，在隔离副本验证历史可读、失败回滚、重入及跨版本拒读，不用回滚数据库抹去外部事实。

**需在设计前定下**：原生对象与材料版本边界、基线保留及三类读取权限、无远端绑定的真实本地来源、许可业务键与终局未执行证明的信任方。**可在实现时实测**：本仓离线冷构建资源和缓存可复现性、真实分词/上下文成本、App Server 工具隔离、网关分页与响应容量、条件基线保护、CI 身份与日志回取。另需用两轮样本验证 [008 的 stop_work](../../../crates/store/migrations/008.sql#L74) 在更新基线授权时不会使合法历史前驱无法用于独立回退；这是风险，不是对尚未实现的 .7 回退路径判失败。当前不宣称已验证任何自举等级。

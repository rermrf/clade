# M5.5.1 · 图书目录检索草稿

[项目入口](../../README.md) · [协议与版本边界](../../docs/changes/clade-m5-5/spec.md#flow) · [真实 CLI 回归](../../tests/support/project.rs)

这是**文档**示例，不是可执行的项目配置。新协议没有分页范围，也没有批准、调度、构建或发布操作。未给已有 CSV 记录增加默认值。两个入口的请求 ID 隔离，**文档 ID 共用同一工作区命名空间**，不能借相同 ID 改换文档种类或仓库。

## 只在专用测试库运行

无需手动配库的方式：在项目根目录执行 `powershell -NoProfile -File tests\postgres\check.ps1 -M1`。它创建临时 Docker 项目，执行本阶段测试及原 M1 套件并清理，不接触已有工作区。与其他 `check.ps1` 套件串行执行。

手动查看：按[根目录 M1 说明](../../README.md)准备独立空库及 `CLADE_PG_*`，保持原安装类型。使用未占用的 `library` 工作区，命令在仓库根目录执行：

```powershell
$env:CLADE_WORKSPACE = 'library'
cargo run --locked --quiet -- migrate
cargo run --locked --quiet -- apply fixtures/m5-5/idea.json
cargo run --locked --quiet -- apply fixtures/m5-5/design.json
cargo run --locked --quiet -- apply fixtures/m5-5/plan.json
cargo run --locked --quiet -- query fixtures/m5-5/show.json
```

三次写入产生 `I@1 → D@1 → P@1`，状态为 `draft`，`effective` 为空。`query show` 返回精确历史内容以及当前 `head/effective/generation`。可以对照 [idea](idea.json)、[design](design.json)、[plan](plan.json)、[show](show.json) 的完整 JSON。

## 修订与比较

`apply` 和 `query` 都接受 JSON 文件或 `-`。示例中每行分别作为一次输入，使用 UTF-8。第一行为 `apply`，第二行为 `query`，第三行为 `apply`：

```jsonl
{"schema":"clade.project.v1","workspace":"library","request_id":"design-2","base_rev":1,"op":"design","payload":{"id":"D","repository":"catalog","idea":{"id":"I","revision":1},"draft":{"body":"匹配书名或副标题。","paths":["src/catalog/**","tests/search.rs"]}}}
{"schema":"clade.project.v1","workspace":"library","op":"compare","payload":{"document":{"id":"D","revision":2},"base_rev":1}}
{"schema":"clade.project.v1","workspace":"library","request_id":"plan-2","base_rev":1,"op":"plan","payload":{"id":"P","design":{"id":"D","revision":2},"body":"增加副标题用例。"}}
```

- 新建省略 `base_rev` 或使用 0；同名修订必须提供当前头的 `base_rev`。正文非空、最多 65536 字节，设计 `draft` 仅接收 `body` 和 `paths`（1–32 条，沿用 Git 相对路径和尾部 `/**`）。需求的仓库、设计的仓库与需求 ID、计划的设计 ID 固定。更新引用须指向现行版本，计划从设计取得代次，需求不能跨仓使用。
- 同一调用身份、协议、工作区中，用同一请求 ID 重投相同写入返回原决定；改载荷返回 `request_id_conflict`。旧基线返回 `revision_conflict` 和变化字段，不覆盖新头。`compare` 只比较同一文档的两个精确修订，示例结果为 `/draft/body`、`/draft/paths`。冲突或改动后需以新 ID 重新提交。
- `restore` 写入的 `payload` 是 `{ "id":"D", "revision":1 }`，外层带当前 `base_rev`；只追加旧内容，依赖过时拒绝，不恢复批准。已生效设计只能用 `amend`（同 `design` 的完整载荷）追加修订；草稿自身不生效，开发审批另见[工作单](#work)。普通设计修订后原计划仍可读，必须显式重绑，不隐式升级。
- `show/outline/export/lineage` 的读取载荷都用 [show.json](show.json) 的 `document`，`read` 另带 `sid`。原 M2 搜索和章节投影仍按仓库可见性工作，草稿命中不代表路径授权。隔离仓库的旧版本、计划及索引均不得用来取回正文。
- 正确识别新版后，输出回显 `schema`、写请求的合法 `request_id` 和 `result`；业务或格式错误在 stderr 返回 `error` 对象（`code/ref/retry`），退出 2。`retry` 仅表示可以用**原 ID 和原载荷**重查请求结果。无法读文件或解析出信封时沿用旧错误形状。未知 schema 拒绝，不退回其他解释器。

## 可选的精确计划绑定

无契约的原草稿仍可读写。M5.5.2 在相同信封内增加了[配置、动态验收与影响查询](contracts/README.md)。一旦计划绑定验收，后续修订不能隐式移除绑定。新版 `show` 为现行修订返回 `revision_ref`，供冻结时精确引用。

<a id="work"></a>

## M5.5.3 · 工作单审批

**复验**：在项目根目录运行 `powershell -NoProfile -File tests\postgres\check.ps1 -M3`，使用已安装的 Chrome、Node、Playwright Core、Rust 和本机 Docker。脚本校验随机 PostgreSQL 数据目录，再创建单独数据库。无需真实账号、GitHub 或推理服务。

[夹具驱动](../../tests/support/work.rs) 从 [Go 向量](contracts/vectors.json) 扩展出修改 `src/catalog/search.go` 和新增 `src/catalog/test.go` 两个写规则。先执行 `migrate`，经 `apply` 建 I、D 和同仓库规范页 Guide；管理员登记注册表；经 `registry.current` 取回当前 Ref，再依次 `profile.put → acceptance.put → plan` 并发布 [M3 图](../m3/review.yaml)。所有新引用均以本次响应为准，不能拿原向量中的旧摘要代替。试验用非模拟安装来验证真正的 WebAuthn 流程，输入来源始终是 `fixture`。

**信任边界**：项目请求不能登记管理员授权。[008.sql](../../crates/store/migrations/008.sql) 的 `work_authorities(workspace,repo_id,rev,policy_rev,record)` 由数据库所有者通过参数化 SQL 追加。第一版 `rev=1`，后继连续；`policy_rev` 必须匹配同一工作区及稳定仓库 ID 的现行注册表。`record` 是原始 UTF-8 JSON，见[仅供隔离测试的合成样例](authority.json)。真实使用时必须从独立可信来源核定以下输入，不能信任待审项目提交的副本：

- 来源域、数据库角色与作者主体，带算法的基线提交及树，匹配工具链登记的锁文件路径和原文。服务端对原文字节重算摘要；此处不扫描本机 Git。测试样本的 OID、处理器和主体仅是合成输入。
- 设备池、独立的本地提交生成、检查和只读复核身份及处理器版本，检查者与签发摘要对应注册表。按账号排序的 `members` 明列自然人主体、职责和动作，不从旧角色推导新权。按 ID 排序的 `required` 只列当前、同仓库、明确核定的规范页修订。分词器、上下文字节、保守 token 上限、读取次数和有效期都必须明确。

**命令**：继续使用 `clade.project.v1` 信封。以下为[浏览器试验](../../tests/browser/work.cjs)的操作顺序，不是给现有数据库的登记脚本。

| 入口 | 精确输入与语义 |
|---|---|
| `apply / work.propose` | `payload={order,plan,profile,spec,base,paths,risk,cost}`。`plan` 是文档 ID 和修订，`profile/spec` 为完整 Ref，`base` 为登记的 GitOID，`paths` 等于该配置按字节升序的完整写集。首次 `base_rev=0`；同单同计划换卡须传上一序号及新请求 ID。返回摘要与截止时间，不是授权。|
| `serve` → 工作单审批 | 用 `invite` 登记并在浏览器注册各独立测试账号。每名评审、审批人分别验证通行密钥。只有签批事务重验通过才使设计和计划生效，形成单次 `activate`；封存后只允许对同一候选执行相应本地取证。|
| `query / work.get` | `payload={order}` 默认读开发卡，可另带 `action` 和 `serial` 读具体历史。查看 `status/current/reason/approved/consumed`；`queued` 不等于已领单。原请求重试只重放原响应，不复活资格。|
| `apply / work.withdraw` | 工作区数据库所有者传 `base_rev` 和 `payload={order,action,digest,reason}`，只撤回核对无误的当前卡。开发撤回会停止依赖它的动作。|
| `apply / plan.amend` | 冻结计划显式追加，带原计划基线及 `id,design,body,acceptance`，不能移除验收绑定。设计仍用 `amend`；修订后旧决定保留但不得使用。|

**仅试验**：下游快照由隔离管理员登记到 `work_trials`，不含审批结果。`work.trial` 只按 `order,action,id` 提议既有快照，不能提供目标正文。每种动作另签；送审和合并不互为许可。`work.trial.consume` 使用卡序号 `base_rev` 及 `order,action,digest,effect`，只验证并记录已批准的试验消费，绝不是 CLI 批准、调度或远端执行。送审按 `publish_ref → create_pr` 分两次；合并、提升、回退各自一次，提升与回退不能共用同一部署意图。未有真实生产者时，不开放正式下游入口。自然到期不消除已发生的批准事实；历史回退仍需独立有效的前驱快照、新签署以及现行约束，不能恢复开发权限。

<a id="reader"></a>

## M5.5.4 · 只读上下文与本机录制

**隔离复验**：`powershell -NoProfile -File tests\postgres\check.ps1 -M3` 运行旧审批、工作单、录制器和故障测试；追加 `-ContextIndex` 在同一临时项目中启动 M2 的离线 Lance 服务，另测实际排名与检索中撤权。两种调用串行运行。见[夹具](../../tests/support/work/context.rs)和[黑盒](../../tests/browser/context.cjs)。Chrome 只用测试认证器，设备进程只获临时 token 与端口，不需要仓库、Docker 配置、模型密钥或数据库账号。

**授权**：管理员在隔离库中将 [reader.json](reader.json) 作为 `reader` 字段加入[授权样例](authority.json)的新修订。只允许 `fixture/lab`、`review`、`context-recorder-v1`、`bytes` v1，能力须与登记设备、项目仓库、设备池和验收目标平台一致。`devices` 为可领单的精确设备白名单，`turns` 限 1–8，`optional` 最多 32 个不同来源。示例依赖夹具创建的 Decision 两版同名章节、Prior 旧版设计、Notes、必需页 Guide 和两条写路径。示例 ID、摘要与权限不能当作真实项目登记。旧授权没有 reader 字段，不改变签署字节，也不会收到新任务。

按原工作单流程重新提案、三审和签批。用 `clade device-add reader-a fixtures/m5-5/reader-cap.json` 注册合成设备；令牌只交该设备。设置 `CLADE_DEVICE_PORT` 指向本机 `serve`，通过隔离环境提供 `CLADE_DEVICE_TOKEN` 后，在仓库根目录运行：

```powershell
cargo run --locked --offline -p clade-runner --bin clade-agentd -- context fixtures/m5-5/reader-cap.json
```

此入口只跑一次，只向本机 `/device` 发请求，不启动模型或执行仓库内容。成功只输出 `idle` 或 `context_ready`、实例和摘要。不要将其当作 `once/watch` 的执行回执。通过 `clade query -` 输入以下一行复查实际签署范围、状态和只含引用的上下文历史：

```json
{"schema":"clade.project.v1","workspace":"library","op":"work.get","payload":{"order":"work-1"}}
```

**设备协议**：沿用无 Cookie、无 Origin、Bearer 认证和 128 KiB 请求上限。新信封 `{schema:"clade.device.v2",id,command}` 与旧接口分区。重试必须使用完全相同的设备、ID 和载荷；同 ID 异载荷冲突。除 `poll` 外每次传原 `fence={run,epoch,instance}`，`run` 为本单 ID。每次重查权限、审批、规则、来源、当前实例和时限；不把一次成功响应当作以后仍有权的凭证。

| `command.op` | 行为与限制 |
|---|---|
| `poll` | 传精确 `capability`；返回当前签署的需求、设计、计划、必需规范、规范化验收与逐路径规则原文，以及可选引用。任一必需项放不下即 `context_overflow`，不能截断或绕过。新旧租约共用设备互斥。|
| `context.search` | 用签署路径提名，只返回已批准的可选引用，最多 5 项。每单最多预占 8 次；事务外查询，回来再核权。过旧或不可用时明示降级，只用核准列表。命中不等于发放。|
| `context.read` | 传 `source`、绝对字节 `offset`、`limit`（1–4096）。`section` 须命中确切 `document` 和 `sid`，只含本节标题和直属正文；`appendix` 须按 `run` 明示授权，只读同仓库、同路径、旧版已接受附录的历史定位信息，不推断新验收。仅按 `byte_range` 左闭右开顺序续取，UTF-8 安全；`truncated` 时用 `next` 或查看 `exhausted`。历史标为 `historical`，现行参考为 `informative`。工作区笔记、跨仓库、评论及未获准来源默认拒绝。|
| `context.turn` | `previous` 首轮为 `scope_digest`，后续为本实例上轮 `consumed`；`reads` 为有序、无重复的本实例选读请求 ID。`wire` 是[组装器](../../crates/engine/src/device/context.rs)生成的 `turn/start` 请求字符串。本机录制端独立重组所有必需项与所选字节，逐字节比对，保存来源、计量、检索代次、降级和输入摘要，不留正文。设备不自报成功，不代表模型理解或已产生输出。|
| `heartbeat` / `context.finish` | 续租不算进展。用末轮 `consumed` 结束只读尝试；`context_ready` 不授权编辑、交工、取证或外发。只可核对终态回执，不再返回正文。|

**计量和恢复**：数据库时钟，签批激活起算，`budget.seconds` 与审批截止取早；30 秒租期，约 6 秒心跳，90 秒无进展停租。一个批准下跨实例共享尝试次数、读取次数（最多 128）、发放字节与累计输入额度（各最多 65536）。本地录制窗口为 65536 单位，预留系统/工具/代码 16384、输出 8192，按实际 UTF-8 帧每字节 1 单位计量，单轮至多 40960；这不是实测模型容量。选读不能挤掉必需输入。计量器不符或资料过大须拆单重签。

工作区所有者可用 `apply` 的 `work.control`，`base_rev` 传当前开发卡序号，`payload={order,digest,epoch,action}`，排队未领取时 `epoch=0`，动作 `pause/resume/takeover/cancel`。停用时暂停或撤回工作单，核对 `work.get`，旧实例即使重连也不得重领正文。终止后只保留可审计引用；没有可跨设备、代次或撤权复用的正文缓存。重新提案必须重新批准，禁止回退到旧全文协议。

<a id="candidate"></a>

## M5.5.5 · 从批准基线到只读封存件

**复验**：准备本机 `node:22-bookworm-slim`、PostgreSQL、Chrome、Node、Playwright Core 与 Rust 缓存，执行 `powershell -NoProfile -File tests\postgres\check.ps1 -M3`。可加 `-ContextIndex` 验证本机 Lance。新用例 `work::candidate::editor_seals_one_reconstructible_tree` 使用[独立试验库](../../tests/support/work/candidate.rs)、[真实客户端与故障驱动](../../tests/browser/candidate.cjs)和[合成编辑器](editor/session.cjs)，无需生产数据、个人模型凭据或远端仓库。试验构造的是 B，不是完成任务的提交；本阶段不生成 H。编辑和测试都不是特权容器，模型回复是固定的结构化样例，不能算作真实推理或独立检查。

### 登记和启动

1. 本版只接受受信本地小仓库，Git 对象格式 `sha256`。由管理员从 B 独立提取原始 commit 内容、完整普通文件清单，按路径排序。`work_authorities.record` 在原授权上增加 `editor={commit,files:[{path,text}],model_image}`；`reader` 仍声明设备、轮次和可选章节，但能力必须是新[编辑能力](editor-cap.json)，不能重用录制器的授权。管理员记录沿用 1 MiB 上限，`files` 最多 1024 项，使用普通 `100644`、UTF-8 无 NUL、可移植 ASCII 相对路径，排除隐藏、别名、大小写碰撞、链接和特殊模式。锁文件必须在基线且不可改。Windows 需要本机文件系统支持 `fsutil hardlink list`；无法核对则拒绝。无授权读取的文件仅在受控端参与树重建，不能发给设备进程中的模型或自测容器。
2. `ProjectProfile.toolchain` 与管理员注册的子集一致；此适配器只接受按顺序排列的 `node-test-v1` 和 `structured-edit-v1` v1，组件标识摘要规则见[实现](../../crates/engine/src/project/candidate.rs)。`image_digest` 为离线自测镜像完整 ID 的 64 位小写十六进制部分，`model_image` 同理。两者均须由管理员从可信来源独立核定。首次登记、更换镜像、权限或基线均重新提案、三审和签批。`live` 不可启用。`work.get` 同时给出审批和实际尝试状态，不能将 `approved` 当成已封存。
3. 用 `clade device-add reader-a fixtures/m5-5/editor-cap.json` 在独立试验库登记；只把临时设备身份交给该设备。设置 `CLADE_DEVICE_PORT`、`CLADE_DEVICE_TOKEN`、`CLADE_DEVICE_REPO`（受信本地仓库）、`CLADE_DEVICE_ROOT`（独占且不与仓库嵌套）、`CLADE_DOCKER_ENDPOINT`（本机管道或 Unix 套接字）、`CLADE_MODEL_IMAGE` 和 `CLADE_TEST_IMAGE`（上述两项不含前缀的摘要）。仅在受控宿主执行：

```powershell
cargo run --locked --offline -p clade-runner --bin clade-agentd -- once fixtures/m5-5/editor-cap.json
```

`watch` 也按同一能力走此路径。`candidate.poll` 双向匹配，设备核对 B 原始对象及全树，按签署读范围在实例目录生成快照，不检出 `.git`，不运行过滤器。只批准新增时可无可读基线文件。编辑器输入沿用受控 `turn/start` 帧，含获准的基线资料与硬约束；只有 `node /opt/clade/session.cjs` 这个固定适配入口，stdin 接收一帧、stdout 返回一个严格的 `{edits:[{path,text}],test:"node-test-v1"}` 对象。可接预先审定的离线结构化模型镜像，不能指定 shell、任意命令或网络端点。输出最多 512 KiB，不能据此宣称已支持更大的模型回复。

宿主校验所有路径和字节后才写入独立快照。模型看不到宿主文件；第二个容器只读挂载快照，以固定 `node --test` 运行，临时输出不入候选。两者均 UID 1000、无网络、只读根、无能力、1 CPU、768 MiB、96 进程，单步最多 20 秒，另受原租约和总截止约束。自测退出 0 或 1 仅作设备诊断；验证不通过的结果不能解释为独立绿灯。

### 分块、恢复与对账

`clade.device.v2` 的 `candidate.edited` 固定当前输入和规范编辑摘要，`candidate.begin` 冻结执行引用及有序文件声明；`candidate.part` 按路径和从 0 开始的块序号传小写 hex，除尾块外原始大小 49152 字节，UTF-8 可以跨块。每个请求仍受 128 KiB 限制。最多 32 个文件、每个 ≤1 MiB、总计 ≤8 MiB，并受批准额度约束。重试使用**原 ID 与原载荷**；缺块被拒后补齐须用新 ID 封存。`candidate.seal` 按精确输入和实际字节重建 T 和 D，重取权限后同事务只采纳一次。成功即终止设备写权，不能通过旧 `submit` 或单文件摘要生成新封存件。

使用 `clade.project.v1` 的 `query`，完整信封同 `work.get`。以下只列 `op` 和 `payload`：

| 操作 | 内容 |
|---|---|
| `work.get` | `{order,serial?}` → 查看 `attempt`、`context`、`change_set.digest`、`change_set.record.body`。区分 `context_ready`、`collecting`、`sealed`、`paused` 与 `cancelled`。|
| `candidate.verify` | `{order,reference}` → 传确切的封存摘要，重新读取保留的 B 和已存字节，校验 T/D 和封存摘要。权限仍有效时可复查换卡前的完整性，不能据此复活旧许可。`trusted_evidence` 始终为 false。|
| `candidate.object` | `{order,reference,key}` → 按同一条目的 `before.content.key` 或 `after.content.key` 取回精确字节。额外要求原卡仍获准，不能跨卡、跨项目或从设备接口读任意块。不要把正文写入日志。|

`candidate.failed` 确认失败时暂停；恢复需显式 `work.control`，新代次从 B 开始。提交结果不明先按单号核对，不以新 ID 重发；原工作区和有改动的实例目录都保留。运行中的容器带 `clade.instance`、`clade.owner=candidate-v1`，以完整 ID 关闭；进程异常中止时由容器独立计时并自动移除。若中断在创建后启动前，先核对已无使用者、完整实例 UUID 和本机容器 ID，再用 `clade-agentd discard-created <实例UUID> <完整容器ID>`；仅允许标签一致且未启动的容器，不强制删除，不触及工作树。无法确认时保留并交给操作者处理。

[010.sql](../../crates/store/migrations/010.sql) 将本地对象字节与索引放在 PostgreSQL，同事务落地；已封存对象不能更新或删除。停写备份后由工作区所有者检查未决意图、租约与保留策略；对总时限已过去 24 小时、无未决发送、无封存引用的特定尝试，可由授权管理员用参数化 SQL `SELECT clade.collect_parts($1,$2,$3)`（工作区、开发授权摘要、代次）回收。此操作会删除该次未封存原始分块，日志和诊断引用保留；不得批量清理。恢复需从隔离备份核对，不重放旧写权限。无自动清理任务。

<a id="publication"></a>

## M5.5.6 · 封存候选到单次合并许可

**范围**：只对受信登记的隔离仓库开放。`fixture` 使用本机回环协议，`lab` 使用管理员预置的 HTTPS 托管网关及独立检查端；`live`、模拟安装、未登记目标和旧单文件候选不支持。`publish` 不是通用 Git 命令，也没有合并、部署或发布动作。上游仓库须支持与基线一致的 Git SHA-256 对象；本阶段未接真实 GitHub，不能推定真实托管支持该对象格式。

### 隔离复验

从仓库根目录运行 `powershell -NoProfile -File tests\postgres\check.ps1 -M3`。追加 `-ContextIndex` 可同时复验 v2 实际检索。需要 v10 试验的本机准备条件和 Git SHA-256 支持。无需特权容器、用户 SSH 配置、真实 GitHub 账号或推理服务。

- [隔离数据库](../../tests/support/work/publication.rs) 使用独立库、合成注册表、测试专用审批主体和三种故障场景。先走真实设备封存并销毁设备副本，再生成 H，不读取 Clade 开发工作树作为输入。
- [交付黑盒](../../tests/browser/publication.cjs) 分别拉起[托管与检查进程](../../tests/browser/publication-service.cjs)，服务只监听随机回环端口。托管端有一个真实的临时裸库，PR、组织保护、App 和 GitHub Review 是有状态的协议替身；它只在该隔离仓库创建专用引用。不会连接实际组织。检查进程从 B/H 的对象独立验证父、路径、模式、内容和 T/D。合成任务的只读复核检查两份文件及位置，独立验收由宿主分别启动两个无网络、非 root 的测试容器并逐例比较准确返回值。只看候选退出 0 或候选自测通过不足以签发证明。该复核是实验检查器，不代表人类对真实代码的评价。
- [v11 迁移](../../crates/store/migrations/011.sql) 增加只追加的托管绑定、外部意图、回执、PR 关联、版本化提案、失效记录、汇总证据和单次许可。旧签署对象不改写。相同托管仓库数字 ID 禁止同时登记给旧 `delivery_policy` 和新发布器。旧 `work.trial` 是独立的规则演练，不可消费新卡。

### 服务端配置与隔离

数据库所有者在受控环境向 `publication_bindings(workspace,repo_id,repository_id,config)` 参数化插入一次。`config` 是[严格登记结构](../../crates/store/src/project/work/publication.rs)的 UTF-8 文本，包含同一托管仓库 ID、安装、组织与仓库名、PR 作者与独立复核者数字 ID、可信检查 App、保护策略摘要、构建策略摘要及隔离预发布目标。操作者须另行核对登记的 `repo_id`、B 和实际仓库来源相同，不以可变名称作授权。登记不能经设备或项目 `apply` 自行完成。

- 测试域的 `gateway=loopback`，`local_port` 和 `checker_port` 为两个独立回环服务的端口。HTTPS 实验域两个端口均为 0，`gateway` 是单独核定的服务域名，检查主机为 `checks.` 加该域名。协议根为 `/v1/installations/{installation}/repositories/{repository_id}`。不跟随重定向，不接收 CLI URL、代理、分支名、目标 SHA 或检查结果。网关必须独立验证受信仓库身份和保护策略，拒绝过期写入，使用唯一意图、原子新引用、完整 PR/检查/评审列表及不可绕过的基线条件。**不是将 GitHub REST 地址直接填入此项**。如果没有这些服务能力，不启用写端。
- `CLADE_PUBLICATION_ROOT` 为受控主机已有的独占本机目录，与源仓、设备目录、测试进程隔离。其下按完整 ChangeSet 摘要创建裸对象缓存。固定作者、意图时间、唯一父 B、T 和消息；不执行 hooks、工作树脚本或 Git 过滤器。完整机器差异与可读补丁分别保留，禁止截断，单次 Git 处理限 30 秒，单个输出限 24 MiB。材料无法及时核对时冻结而非自动重新生成。
- `CLADE_PUBLICATION_` 后缀 `READ`、`REF`、`PR`、`REVIEW`、`VERIFY`、`CI` 的服务令牌分别绑定 `read_key/ref_key/pr_key/review_key/verify_key/ci_key`；另有 `REVIEW_PROOF`、`VERIFY_PROOF` 对应 `review_proof/verify_proof`，只在各自受信签发端与验签控制器使用。登记值都是独立材料的 SHA-256 指纹，不填明文。实际凭据来自隔离进程配置，按动作最小化；浏览器服务仅需回查身份。托管侧不接收签发密钥，GitHub 安装权限不下发给设备，测试程序和候选进程不接收上述任何身份。
- 受信项目需冻结 `candidate` 与 `pr` 两阶段处理器及检查，不以 `stage` 代替。当前受控处理器约定 `materialize/review/checker` v1 及固定空参数，按登记摘要逐项比对。检查端凭独立受审配置解释验收，回传含精确材料、来源、时限、日志与签发记录的 `EvidenceSet`。`clade/verify-v2` 关联的是已冻结 Q 和实际检查 ID，不能证明尚未发生的评审。

### 从原始记录继续

`apply` 和 `query` 使用 `clade.project.v1`；`publish` 使用独立受控服务命令文件或 `-`，回执沿用在线 CLI 外层。下列示例是形状示意，必须替换成当前授权对象，不得直接在真实工作区试跑。

```json
{"op":"materialize","order":"work-1","reference":"<已封存 ChangeSet 的完整摘要>"}
```

| 顺序 | 入口和必需输入 | 结果及停止条件 |
|---|---|---|
| 1 | `query work.get` 获取 `change_set.digest`，再 `publish` 同一 `order,reference` 的 `materialize → review → verify` | 先复验封存字节与范围，再核对 H/T/D 和 Git Diff。作者自评、缺少逐路径证明、未解决阻断、错误签发或检查失败均不产生送审资格。|
| 2 | `apply publish.request`，`payload={order,reference}`，首次 `base_rev=0`；浏览器由 `submit_pr` 权限持有人核对并签署 | 固定候选、完整差异、`clade/<reference>`、`main`、PR 正文、披露范围及托管绑定。送审有效期至多 900 秒，不授予合并权。|
| 3 | `publish` 的 `publish_ref`、`create_pr`，另带 `approval` 为准确的送审卡摘要 | 两个意图及发送标记独立持久化。先查分支不存在，再条件创建并核对。只有目标 ref=H 才可创建 PR。若已确认分支而 PR 尚未发出，重新提案只能签“仅创建 PR”，不会推第二次分支。|
| 4 | `publish` 的 `snapshot → ci → evidence` | 回读含已关闭 PR 的完整关联，核对所有文件后固定 Q，CI 之后另取独立评审。错 App、缺页、旧 head、撤评、保护或基线变化均停止。确定性变化使旧提案失效；需要新一轮时，`snapshot` 另传 `previous` 为上轮 Q，再独立执行检查、评审和签署。每个候选至多 32 个提案版本。仅在 Q 失效、没有未决写、有效许可或成功事实且旧代合法关闭后才可换 Q。|
| 5 | `apply merge.request`，`payload={order,reference}`，三名独立评审后由合格人员在网页重新签署；`publish` 的 `authorize` 另传最终卡 `approval` | 签名前后和消费前重看当前事实；签名只绑定该 Q、准确检查和评审 ID、聚合摘要及完整目标。生成一次受时限约束的许可，`merge_sent=false`。这里停止。|

**数据与恢复**：`query publication.get` 携带 `{order,reference}` 查看本轮 H、差异、Q 和证据。返回的许可是历史记录，不是可绕过权限检查的写令牌。`query pending` 包含新旧意图；新版仅用 `publish` 的 `check` 加原 `order,reference` 只读核实。写前先提交发送标记；超时、重启、响应丢失或 `possibly_sent` 不得再 POST。404、歧义、分页或材料缺失保留未决，不能强推、关闭 PR 或删除分支来“恢复”。检查已发生事实和核准下一步分开，权限撤销后不恢复资格。开发自然到期且尚有未完成本地取证时，以当前开发卡序号和 `{order,reference}` 申请 `work.renew`，重新评审签署，`remaining` 只允许未发本地工作，`check_only` 仅查已有动作，不重新发设备租约或更换 H。过期的检查证明不能因补记而变长。

回退时先停调度和写身份，保全缓存、封存件、签署、未决意图和已观察回执。停写备份后才能升级；恢复旧程序须用升级前备份单独建库，先核对已经发生的动作，不能直接降低版本或从备份重发。当前没有真实网关或托管环境验收结论。

<a id="permit-recovery"></a>

## M5.5.G4 合并许可和只读核对

[存储 v13](../../crates/store/migrations/013.sql) 将已关联 PR 的合并审批与每代许可分开保存。旧试验、送审两步和交付协议继续用原消费键。没有显式 v2 交付绑定时止于许可签发。新绑定与查证见[通用可信交付](delivery/README.md)。

1. 先用 `publication.get` 和 `work.get` 核对工作单、封存引用、当前 Q、审批包、许可代次、前驱、截止及后继。历史卡按原 `serial` 查询。权限、证明、候选、同一 PR 的互斥状态和数据库时钟仍须实时复查。仅看 `available`、`historical` 或 `merge_sent` 不能决定发送。
2. 仅签署窗口到期且未签发，或账本完整、许可为 `unsent` 且自然到期时，以当前合并卡序号为 `base_rev`，对原 `order,reference` 再次申请 `merge.request`。如 Q 仍有效，核对原 B/H/T/D、N、证据及新代次。重新完成三审和 WebAuthn，只将新卡摘要用于 `authorize`。旧卡不能重放。若 Q 失效且前代已合法关闭，另取 Q、CI 和独立复核。撤权、失效的候选验证、未决写或冻结均不能靠改引用或 `work.renew` 解除。
3. `query pending` 列出需核对的意图。对合并项使用 `clade publish -`，输入 `op=check`、原 `order,reference` 和 `previous` 为确切的 intent。G4 只返回本地账本。标记提交后的崩溃、超时、404 和来源不明均按 `possibly_sent` 处理。不得重发。受信端必须对原请求签署带关闭水位、无在途且永久排除迟到效果的 `not_applied` 证明，才允许按政策重新申请。已确认执行 `confirmed` 永久关闭再次合并，资格另核。矛盾回执保留并冻结。
4. 升级前停写、排空旧写者、备份并保存外部最高发送水位。旧许可保留原消费及截止，映射为首代待核对，旧卡不能沿旧路签发。缺键、来源冲突或恢复库有未核实的托管历史时隔离工作区。逻辑恢复先执行原 `baseline freeze` 流程，保留未决并核对原意图。物理恢复或相同库身份无法由库内数据识别，必须先停写隔离并从外部证明单写者和完整水位。当前无自动解除合并隔离的接口。回退保留新库审计，只读使用旧备份，禁止改版本、删行、清理唯一索引或双写。
5. 专项复验在独立测试环境执行 `powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -PermitRecovery`。仅此隔离驱动在 `delivery-lab` 构建、专用临时库和回环替身中注入发送边界与签名观察。使用一次性独立执行身份和证明密钥，不给候选。测试库切换决策时钟，配套对端同步前移，原短证明测试仍在普通 `-M3`。不得将试验意图或回执用于实际托管。

<a id="native"></a>

## M5.5.G1 · 原生基线（存储 v12）

交接复验另见 [G1 原生候选交接](../m4/README.md#native-handoff)。本机双进程、双引擎和真实模型三者分别取证，不得互相替代。

这是 [G1 规格](../../docs/changes/clade-m5-5/spec.md#g1)的对象存储与互操作入口，不是通用工具链或真实模型入口。旧内嵌授权、`clade.device.v2` 和 v1 证明仍走上文小型 SHA-256 试验链。新登记也仅配合原有受限编辑器、`fixture/lab` 和独立检查使用，不放开 live、任意命令、外部推送或合并。

### 管理员操作

原生登记、钉住和回收只允许非模拟安装的工作区所有者。为兼容旧库，模拟安装仅允许 `freeze/verify_all/resume` 恢复自身，不得变更安装类型。预先备份并 `clade migrate`。只有本机管理进程使用 `clade baseline -` 从 stdin 读取单个 JSON，也可传管理员持有的本地文件；不经 `apply`、浏览器、模型或设备提交。沿用 `clade.m1.v1` CLI 外层，以下列的是命令正文，实际结果取 `result`。操作示例仅针对专用隔离副本，所有名称及配额都要按实际策略核定。

1. 独立核准 `repo_id`、不可变来源标识 `source_ref` 和完整 B，`CLADE_BASELINE_REPO` 指向**受信的本机仓库根目录**，不可由项目提供，不使用不受信的本地 Git 配置、alternates、网络文件系统或稀疏缺件仓库。先交叉核对 `git rev-parse --show-object-format`、`git rev-parse HEAD`。例如审计输入：

```json
{"op":"stage","repo_id":"clade","source_ref":"isolated-62ca0ce","base":{"algorithm":"sha1","value":"62ca0ce74730c6448dd3e7a398d3846b964cd7e2"},"policy":{"max_bytes":4194304,"max_objects":4096,"page_size":32,"storage_bytes":16777216,"grace_seconds":86400}}
```

2. `stage` 只读 Git、核完整普通树，在同一数据库事务内写清单、原始对象及按仓库分区的 OID/内容摘要索引，返回 `snapshot` 和 `baseline`。任何中断无半份授权。`policy` 无默认值：文件合计上限 1 字节至 16 MiB、去重对象数 3–8192、每页 1–64 项、工作区快照逻辑字节上限（含清单、策略及描述符，最大 1 TiB，不是物理磁盘配额）、退役后宽限 1–31,536,000 秒。单文件与原始提交各 ≤1 MiB，最多 1,024 个文件；普通 UTF-8 无 NUL，模式 `100644`，ASCII 可移植路径。`.agents`、`.gitignore` 等仅保留，禁止 `.git`、别名冲突和特殊模式。SHA-1 只用于 Git 原生互操作；内部摘要仍为 SHA-256。
3. 后续命令均以 `repo_id,snapshot` 精确定位（`snapshot` 为上一步返回值，非 Git OID）。`op=page` 另给从 0 开始的 `page`，按 `pages` 取齐 `entries`；`op=verify` 重验整个闭包。核对 `manifest_sha256` 及策略，不能将仅含允许读取文件的目录作为基线。
4. `op=pin` 另给 `rev`（下一连续授权修订）、`policy_rev`（现行登记版本）、`authority`（严格 UTF-8 JSON **字符串**，保留原始键供重复检查）。参照[旧样本](authority.json)的身份和服务字段；新正文加 `schema:2`、`baseline`（原样使用 stage 返回对象）、`model_image`（可信镜像摘要）、编辑 `reader`、单独批准的 `compile`（排序唯一的编译/自测精确路径数组，包括必要的新文件槽位），`base,tree` 对应 `baseline.base,baseline.base_tree`，`locks` 每项只含 `path,sha256`，与策略和快照实物一致。不得含 `editor`、源码或锁原文。见[实际构造与反例](../../tests/support/work/native.rs)。原工作区规则仍生效：新授权会终止相应旧资格，签署和设备租约不能继承。Pin 不签发开发权。
5. `work.propose` 使用 `clade.project.v2`，`work.get`、`work.control`、`work.withdraw`、`work.renew`、`candidate.verify/object`、`publication.get`、`publish.request` 和 `merge.request` 对新工作单也须使用 v2；配置、验收、旧工作单和原 trial 仍用 v1。签前核对 `clade.work.v2` 中的 Git 格式、完整清单、路径与权限；签后用 `clade-agentd native-once fixtures/m5-5/editor-cap.json` 协商 `clade.device.v3`（仅沿用原编辑能力）。G1 仅支持原受限编辑器的单个测试挂载，实际可读路径和新写槽的并集必须与单独批准的 `compile` 精确相等，否则拒绝，不自动扩大范围。点路径不得作为明确读规则或编译输入；仍受旧单帧、读数量和自测限制，不能据此宣称支持 Rust 自举。`change_set/2` 绑定基线引用，`EvidenceSet/2` 按角色核 B/H/T 原生 OID、原始内容 SHA-256 和独立材料域摘要；旧记录不改写。

### 保留、恢复与回退

- 所有读取与变更按工作区锁串行。`hold` 和 `release` 须带同一个唯一 `reason`（审批/备份事件 ID，不写敏感信息）；释放后再次保留换新 ID。对未钉住且无使用者的快照，先核对清单后 `retire`，过宽限再 `collect`。只有未被引用且无保留的整份快照才可回收。收集栅栏、登记记录和身份索引保留，不重用已收集 ID。现行授权必须保留；只有已被替代且从未产生工作单的授权才允许管理员按退役流程解除保留。任何已发工作单（含封存、证明及其后继）永久钉住。撤权不删除对象。相同 `stage` 输入可幂等重取有效快照。物理回收只释放载荷，索引与描述符配额继续保留。数据库外的磁盘空间、备份及日志另行限额与监测。
- 升级和备份前停写，盘点权限、实例、未决意图与所有快照，给未绑定快照加保留；同一水位备份数据库（含清单、对象、授权、候选分块、证明、审计）及 `CLADE_PUBLICATION_ROOT` 的 H 缓存，分别保管验证配置和身份材料。恢复只在隔离环境、停用设备和出站身份后进行。见下方恢复栅栏。`{"op":"verify_all"}` 按工作区复算未收集的快照和授权根；与备份清单核对，另核封存件、缓存 H、待查意图、角色及截止，取消旧租约，查明所有外部事实，显式重授权后才开新工作。`verify_all` 不是恢复写权限或重发命令。缺件、冲突或 `material_unavailable` 保持冻结；已发只查，不得从当前设备补写旧对象。
- **恢复栅栏**：只在已核准停写、保全现状并确认影响后，由所有者对每个工作区执行 `{"op":"freeze"}`。它会持久冻结该工作区、提升访问代次、撤销原设备与工作单资格、取消活动调度并使未用邀请、浏览器会话和挑战失效。此操作不宜用于日常校验。逻辑恢复若库名或数据库 OID 改变，程序会阻断普通命令，但同名同 OID 或物理副本无法自动辨识，故须在备份水位前写入冻结记录，恢复副本上线前亦必须再次冻结。
- `verify_all` 逐根核对授权边、完整基线、已封存块、H 原文与证明关联；核验发现缺件将强制冻结；该操作可能撤销当前授权，须先停写确认影响。恢复原生封存件时须配置同水位的 `CLADE_PUBLICATION_ROOT` 和原检查/复核验证材料；管理员专用 `baseline_proofs` 保存原始签发信封，备份按敏感材料保管。冻结后允许 `query pending`、原 `publish` 的 `op=check`、`deliver` 的 `op=check` 按绑定只读查证、登记已发生事实。发布项用 pending 的 `run` 作 `order`，另传同项 `reference`，不允许发送新动作。缺证保持冻结，不能清除标记解冻。保留独立核对记录后，使用 `{"op":"resume","generation":1,"reconciliation":"<64位摘要>"}`，其中 generation 必须换为最后一次冻结返回值，reconciliation 为管理员核准的实际对账报告 SHA-256。仅核验通过且没有未决写才开放，原权限不复活，设备需重新登记。该摘要不是外部事实证明，不代替独立对账。
- v11→v12 增量升级，不复写旧记录。回退先关闭新版入口、停止 GC、保留未决及原证据，确需旧客户端时只恢复升级前隔离副本并重新对账，禁止修改版本号。可在完整本地历史上运行 `cargo test --locked --offline -p clade-store --lib original_native -- --ignored --nocapture`；[P3](../../tests/postgres/check.ps1) 的 `-M3 -ContextIndex` 在一次性本机库中覆盖真实快照、两格式隔离发布、并发与备份故障。

<a id="service-contracts"></a>

## M5.5.G5 隔离服务契约

在仓库根目录运行。第一条只需本地 Cargo 缓存，含双 Git 格式、计费与冲突、重启查证、同提交多构建、安装和回退。第二、三条另需可信专用 Docker 环境、已有离线镜像、Chrome 和仓内浏览器测试依赖。按所在环境选择专用 Docker context，禁止连接生产引擎。第二条的 `RustImage` 为本次已核验的 G2 Linux 镜像 ID，换镜像须重验来源、工具和平台。

```powershell
cargo test --locked --offline -p clade-store --test service -- --nocapture
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -ServiceContracts -RustImage sha256:786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -PermitRecovery
```

- 两个脚本串行使用各自的一次性 PostgreSQL 项目。联测在同一引擎的非特权设备上重走 G3 合成会话。从 .7 起在开发前冻结六个阶段，另登交付 v2 映射并以错误签发身份作拒绝对照。检查 `PASS: Local to delivery v2`，再核 `PASS independent H=` 与 `PASS: G5 signed Local continuation` 中的 H 一致，并核 N、Q、三条 Local 意图和唯一 ChangeSet。签署使用虚拟认证器。签前快照只访问本机回环，后续服务按规范字节走进程内隔离对端。CI 使用离线向量，保留原始独立验证日志。第三条另核旧版许可和第四代意图。
- 仅试验域接收 `clade.service.v2`。服务实例、角色指纹、政策和控制器账本根在调用前固定。通知只触发重新读取。旧 `/github`、`.6` 与 v5 路由不接收新版发送权。正式资格向量只做离线比对。没有真实推理、真实 GitHub、受保护 CI、制品发布或部署。
- 隔离测试在临时目录保存调用方、服务方、跨项目计量的独立账本。每本账的外置水位须与数据目录分开保全。仅在试验中使用，密钥临时生成。每个事务快照上限 4 MiB，最多 4095 次写入，达到上限停止。单次请求上限 1 MiB。模拟的费用以最小单位计，按最终规范请求字节的输入上界、未缓存价、强制输出上限和附加费预占。该计量方式尚未核准用于任何真实提供方。
- 遇到中断或证据冲突先停止新版写，保存原签名请求、角色验证材料、账本与水位。完整历史用 `reconcile` 按原键查证。遇到 `history_gap` 时只可用独立保存的签名请求经 `investigate` 查证，不得补标、退款、重发或另开项目绕过。两份历史均落后时不能由这套试验存储自行判定，需外部可信水位及人工核对。测试结束由临时目录所有者和脚本清理，保留专用离线镜像。

<a id="codex-offline"></a>

## M5.5.G5.5 Codex App Server 离线实验

只在可信专用 Docker 环境运行，沿用上文的浏览器、PostgreSQL、G2 离线镜像和本地依赖。执行前核对 Docker context、固定镜像和空闲端口。脚本只使用临时测试库、虚拟认证器和测试密钥。不要传入个人 Codex 配置、模型凭据、宿主控制套接字、业务仓库或任何上游 URL。下列命令从仓库根目录逐个运行，每次等项目清理后再运行下一条。

```powershell
$rust = 'sha256:786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a'
docker image inspect --format '{{.Id}}' clade-executor:0.180.0 $rust
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -CodexOffline -RustImage $rust
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -CodexHandoff -RustImage $rust
foreach ($case in 'lost','stop','refused','limited','slow','tool') {
    powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -CodexOffline -RustImage $rust -CodexFault $case
    if ($LASTEXITCODE) { throw "Codex fault $case failed" }
}
```

- 镜像 ID 第一个须为 `sha256:ea3a10ef176087c7d1edb1527d2ef5e0096f5e6b0716aba30648d7b4aacbef44`，第二个须与 `$rust` 相同。版本或脚本变更须按[验收记录](../../docs/changes/clade-m5-5/plan.md#g55-record)重新核实二进制、两套 Schema 和隔离回显。设备协议仍为 `clade.device.v3`。仅显式登记 `clade.agent.v2`、同版签署、激活并持有单独许可的试验单可认领。审批页须显示合成回复、本机回环、不保留正文、4096 字节输出、0 USD 和无交付资格。
- `-CodexOffline` 用货架微仓核 `PASS: G5.5 offline sealed`、八次合成请求、三次 Cargo 观察和 `PASS independent H=`。脚本答案只存在于[隔离对端](../../tests/browser/offline-codex.cjs)，检查器按源码策略给出可否决意见。该结果不证明自主开发、真实独立代码审查或 L1/L2。`-CodexHandoff` 改用单页小样，须见 `local-rehearsal`、两代累计六次调用和两次自测。本机两设备共用一个引擎。只有另获 B0 授权后才可走专用的双引擎入口并核实两端真实容器及 `docker-peer`，禁止继承以前的特权授权。
- A6 另用 `powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -CodexOffline -CodexExperiment -RustImage $rust`。检查 `PASS A6 synthetic audit`、八次回环请求、真实 Cargo 三类结果、唯一封存和独立隐藏测试。另在默认 workspace 构建后运行 `node --test tests/browser/a6.test.cjs`。真实提供方请求构造可离线核对，HTTP 由本机替身响应。准入和真实试验的身份、账本、工作单及停止条件见 [A6 操作说明](../../docs/changes/clade-m5-5/a6-readiness.md)。不要把真实密钥交给这些测试。
- 故障组先核已预占但未发送时的撤权与换代，再分别注入丢回复、受控停止、认证失败、无签名限流、慢分片或有签名的伪工具结果。只核对原调用，禁止重发或产生候选。一次发送标记仅代表可能发送，实际到达数由回环对端独立记录。这一组只运行旧离线许可，不访问真实账户或服务。
- 中断时立即停新认领、披露与采纳。保全原许可、独立校验材料、工作单、备份和事件，按原 Fence、调用号与摘要查证。输入回放只回摘要，结果丢 ACK 用 `lookup`，封存丢 ACK 核原引用。旧代关闭后，无发送标记可在锁内记 `not_sent`。已有标记时只认原 `codex_observed` 或独立签名导出 `observed-<body_sha256>.json`，只核销未采纳的已执行事实。缺证明、冲突或只收到 429 时保持冻结，不能重签绕开。
- 结束时查本次项目、容器、卷、网络和设备根目录，失败现场须先核归属、无在途且证据已保全。禁止按名称前缀批量清理。回退先冻结新版任务并核清未决，保留 v13 原库和 v2 审计。旧客户端只能处理原协议的任务，不能接管 v2 或重发原调用。专用镜像保留。

### G5.5 专用 B0 复验

**仅在单独授权的专用 Kiri 环境执行。** 先核对 [B0 记录](../../docs/changes/clade-m5-5/plan.md#g55-b0)、本机离线组、镜像 ID 与可用磁盘。若缺少临时对端和旧编辑器镜像，可用本地已核缓存分别在 `infra/peer` 和 `fixtures/m5-5/editor` 执行 `docker --context kiri build --network=none --pull=false --load`，使用本轮唯一标签，核实 ID 后再继续。缓存不足或 ID 不符即停。以下脚本启动临时特权 DinD，禁止在普通开发机运行，禁止另挂宿主套接字。每次只跑一个项目。

```powershell
$env:DOCKER_CONTEXT = 'kiri'
$env:CARGO_NET_OFFLINE = 'true'
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M4 -Handoff -PeerDocker -AgentHandoff -CodexHandoff `
    -PeerImage sha256:6ae17feb584c3fd2d2794064a9c331f28f13270441dd06b31bcc3df678f1fee6 `
    -EditorImage sha256:40ba77e7a412c8bb9b893da98c1e3515aad012c8a6691441d5d78bb4d6cab6a1 `
    -ProcessorEditorImage sha256:ea3a10ef176087c7d1edb1527d2ef5e0096f5e6b0716aba30648d7b4aacbef44 `
    -ProcessorRustImage sha256:786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a
if ($LASTEXITCODE) { throw 'G5.5 B0 failed' }
```

逐项核对两个不同的 Engine、私有 cgroup、仅对端特权、两套无网络执行容器及镜像。以 `PASS: G5.5 verified roles, metering and Diff`、`handoff docker-peer`、六次合成请求、两次自测、零外发及付费、独立 H 与历史双格式回归共同判定。检查项目、容器、卷、网络、临时目录和临时镜像标签，不删除他人或长期资源。B0 授权不可跨轮沿用。后续实验先看 [A6 准入清单](../../docs/changes/clade-m5-5/a6-readiness.md)，这里的命令均无真实模型通道。

## 兼容与恢复

[006.sql](../../crates/store/migrations/006.sql) 在迁移事务内扩展可见性视图，按首版设计为计划继承仓库，令旧索引失效并将存储升级到 v6；此后 [007.sql](../../crates/store/migrations/007.sql) 添加契约存储并升级到 v7；[008.sql](../../crates/store/migrations/008.sql) 增加工作单、动作消费与撤回记录并升级到 v8；[009.sql](../../crates/store/migrations/009.sql) 增加只读尝试与引用日志，升级到 v9；[010.sql](../../crates/store/migrations/010.sql) 增加分块与候选存储，升级到 v10；[011.sql](../../crates/store/migrations/011.sql) 增加受控提交与托管意图、提案、证据和许可，升级到 v11；[012.sql](../../crates/store/migrations/012.sql) 增加原生基线、原始对象、保留根与回收栅栏，升级到 v12。[013.sql](../../crates/store/migrations/013.sql) 增加合并许可代次、事件和恢复隔离，升级到 v13。[014.sql](../../crates/store/migrations/014.sql) 新增独立交付意图、观察、结果、附录、资格事件和水位，升级到 v14。只在确认停写、备份、旧动作已排空或可查证时执行。旧库 `simulation` 标志不变；旧客户端不能继续在线访问。索引可用原 `reindex` 按新请求 ID 重建，重建前允许显式降级到权威正文搜索。旧签署 JSON、收件、发件、回执、附录和 v1/v2 事件不重写。发布页将旧版推断与实际验证退出码分栏；`actual` 仍是旧推断，不是新版逐项观察。

失败时迁移整笔回滚。升级后需回退先停写、保留新记录与审计，在隔离库恢复升级前备份，只读核对未决动作和实际指针，再决定切换。不得改小版本号、从备份盲发动作或复用旧授权。此过程不涉及真实发布或自动降级。

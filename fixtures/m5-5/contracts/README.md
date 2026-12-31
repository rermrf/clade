# M5.5.2 · 冻结项目配置和动态验收

从[图书目录草稿](../README.md)开始。`frozen` 表示特定版本的内容被冻结，**不代表批准，也不授予执行、签发、网络或部署权限**。本阶段没有新的发布入口。`registry.current` 查询的是受控能力来源，不是建立管理员身份的接口。

## 最小验证

在项目根目录运行（已安装依赖，数据库套件按[计划](../../../docs/changes/clade-m5-5/plan.md#runbook)串行）。

```powershell
node fixtures/m5-5/contracts/golden.cjs
cargo test --offline --locked -p clade-engine --test contracts
powershell -NoProfile -File tests\postgres\check.ps1 -M1
```

[Node 侧](golden.cjs)独立计算[引用金样](vectors.json)和[签前、封存字节](evidence.json)。[引擎测试](../../../crates/engine/tests/contracts.rs)对比相同输入；[CLI 集成](../../../tests/support/project/contracts.rs)创建一次性数据库，用实际命令冻结、绑定和查询。样本中同名仓库在不同测试库相互隔离，不能把四份 `registry@1` 同时登记进同一个库。Go、TypeScript 是**契约样本**，没有运行任何配置命令或真实编译。CSV 使用原套件两种范围，分别核对预演和回执；新规则只作对照，不替代旧门禁。

## 管理员与项目的边界

- **仅受信数据库管理员**维护 [007.sql](../../../crates/store/migrations/007.sql) 的 `clade.project_registry`。独立工具以参数化插入 `(workspace,repo_id,rev,repository,record)`；`record` 是完整原始 UTF-8 JSON 文本，保留重复字段以便拒绝。工作区锁下从 1 连续追加，固定 `repo_id ↔ repository`，旧行禁止修改或删除。登记时不得使用来自待测项目的注册表副本作为信任来源。CLI/Agent 没有登记、修改策略或签发证据的命令；数据库所有者仍是受信边界。测试库初始化见 `register`，只用 `fixture` 域。
- 可信本地 ID 与托管仓库数字 ID 分开，登记不需要 GitHub 安装映射。注册表提供冻结工具链与锁输入快照、精确受控处理器及参数组合、必选检查、检查规则、签发主体和验证器版本；只允许选择其中子集或缩小预算。所有必选检查均须包含，不允许通过项目覆写比较器、超时、结果类型、验证者或预期。没有任何解析为 Shell 的步骤。锁文件摘要来自管理员核准的快照；本阶段不扫描任意工作树，实际基线锁核对另属开发授权阶段。
- `origin` 从登记记录取得；不得通过请求声明。模拟安装或 `delivery-lab` 构建不能登记使用 `live` 输入。没有有效策略拒绝冻结。更新锁、停用检查器或收紧范围，都要追加新策略修订；全局撤回用后继记录 `enabled:false`。历史不回填；恢复时追加合法新版本，不能恢复旧资格。

## 从样例构造请求

下列代码**只生成 JSON 文本**。假设管理员已在独立 `library` 试验工作区登记 `vectors[2].registry`，并按上一节创建 I、D、P 第一版。实际使用时应以本次 `registry.current` 和 `show` 返回的值替代测试向量；不同仓库、工作区或文档内容使用金样引用会被拒绝。

```js
const v = require('./fixtures/m5-5/contracts/vectors.json').vectors[2];
const common = {schema:'clade.project.v1', workspace:'library'};
const put = ({kind, id, repo_id, body}) => ({...common, op:kind+'.put',
  request_id:kind+'-1', base_rev:0, payload:{repo_id,id,body}});
const read = (op,payload) => ({...common,op,payload});
const bind = {...common, op:'plan', request_id:'bind-2', base_rev:1,
  payload:{id:'P', design:{id:'D',revision:1}, body:'读取目录，验证存在和不存在的书名。',
    acceptance:{spec:v.ref,tasks:['search']}}};
for (const message of [read('registry.current',{repo_id:'local-books'}),
    put(v.profile), read('profile.get',{reference:v.acceptance.body.profile}),
    put(v.acceptance), bind, read('acceptance.get',{reference:v.ref}),
    read('contract.impact',{reference:v.profile.body.policy_ref})]) {
  console.log(JSON.stringify(message));
}
```

依次把每一行保存为单独 UTF-8 文件或通过 stdin 传递。写为 `clade apply -`，读为 `clade query -`。先有需求和设计、再有验收契约，**计划引用验收，不反向引用**。旧无绑定计划保持可读；一旦已绑定，后继不能省略绑定或通过 restore 退回未绑定的修订。绑定仍是 `draft`，不创建卡、任务或外发意图。

| `op` | 载荷或响应 |
|---|---|
| `registry.current` | `repo_id` → 精确注册表 `reference`、来源、仓库与启用状态；不暴露注册表正文 |
| `profile.put` / `acceptance.put` | `repo_id,id,body`；首次 `base_rev=0`，更新须用确切版本和新请求 ID。校验后原子追加，只返回不可变 `reference`，重试的旧响应不是当前资格 |
| `profile.get` / `acceptance.get` | `reference` → `record,reference,status`；`record` 不含自身摘要。`show` 现行修订的 `revision_ref` 包含完整内容摘要而非只哈希正文 |
| `plan` | 原载荷可附 `acceptance:{spec,tasks}`；任务集按 ID 严格升序，必须与契约完全一致。`show` 返回 `binding_status`，`compare` 返回 `/acceptance` 差异，`lineage` 保留精确绑定 |
| `contract.impact` | 传入确切 registry/profile/acceptance 引用，`contracts` 包括未绑定的后继依赖，`items` 是受影响计划修订与是否为头。每类每页至多 50，各用 `more_contracts`、`more` 判断；续查带上两类各自已读最后的 `after_contract`（Ref）及 `after`（DocumentRef）。排序分别为种类/ID/版本和文档 ID/版本，分页期间有变更须从头复核 |

状态按当前事务重新判断：`superseded` 为同 ID 已有新修订，`withdrawn` 为策略撤回、更换或权限代次失效，`stale` 为依赖过时；`policy_unavailable` 仅供受权读取历史，不能用于新绑定。缺少登记或仓库隔离则拒绝。查询没有自动重绑副作用，仍按旧规则处理 `request_id_conflict` 与 `revision_conflict`。

## 数据、判定和恢复

- [类型定义](../../../crates/engine/src/project/profile.rs)：集合按 ID、路径或阶段名称字节升序且无重复；工具、目标、读写路径、锁输入、环境等使用有界清单，写路径为精确普通 Git 路径，读取可用末尾 `/**`。`project_root` 为 `.` 或仓库相对目录，锁文件、读取和写入必须在其内。单任务 10–3600 秒、1–8 次，最多 32 文件和 8 MiB，本阶段仅核对约束。`params` 和 `inputs` 是有序的登记值，不是自定义命令行。
- [验收定义](../../../crates/engine/src/project/acceptance.rs)：最多 128 项任务、256 条判据。任务与判据的声明 ID 全局不重复。任务依赖有向无环，每项任务和启用阶段都有必选判据；每条来源必须引用同一需求或设计。与 `Page(Plan)` 的 Markdown 格式校验分开，不执行 `=>` 后文本。观察类型为 `exit/count/text/members`；比较器为 `equal_v1` 或仅对计数的 `at_least_v1/at_most_v1`。
- [验证接口](../../../crates/engine/src/project/evidence.rs)：受信调用方提供当前注册表、完整预期输入、排除主体、时钟和期限。基线 `base` 为 `{algorithm,value}`，分别按 `sha1`/40 位和 `sha256`/64 位小写 Git OID 核对。`subject_facts` 是外部权威事实的摘要，不由报告提供期望值。`Verifier` 只提供验证与日志核对，测试见证器不是生产签发器。必选项恰一次且全部通过；可选诊断可缺席，但已提交的结果必须形状正确且状态一致，跳过/超时拒绝。声明摘要不含 `attestation_ref`，外层记录摘要包含它；只有新对象使用[规范编码](../../../crates/engine/src/project/canonical.rs)。
- 升级前停写、备份、核对未决动作；在原专用库、原安装类型下 `clade migrate`，本节交付时升级到 v7，当前版本及撤回见[工作单与恢复](../README.md#work)。历史版本及签署对象不重写。需要撤回时停用注册表并停止新写；若需回用旧程序，在隔离环境恢复升级前备份，保留新增记录与审计，先查证在途意图，禁止改小存储版本或重发动作。

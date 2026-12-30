# M2 · 知识库与迁移

[根目录运行指南](../../README.md) · [M1 的工作区、配置和错误格式](../m1/README.md) · [验收及评测表](../../docs/changes/clade/plan.md)

## 从模板走到查询

使用本机 Docker 引擎。先按根目录 README 设置 `CLADE_PG_*` 并启动 PostgreSQL。只用文档和路径功能时可跳过 Lance 镜像及容器两步。使用**单独的本机开发数据库**，安装配置须与第一次 `migrate` 一致；这里以模拟安装为例。不要将此脚本用于生产。

```powershell
$env:CLADE_PROFILE = 'simulation'
$env:CLADE_WORKSPACE = 'docs-demo'
$OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding
cargo build --locked --features simulation
$cli = '.\target\debug\clade.exe'
& $cli migrate

# 本地构建一次。Dockerfile 仅复制 SDK 依赖清单，不上传 Markdown。
docker build --load -t clade-lance:0.40.0-v1 ./infra/lance
docker compose --profile knowledge up --no-build --wait postgres lance
$env:CLADE_LANCE_CONTAINER = docker compose --profile knowledge ps -q lance

# 默认预演：不要省去核对文件、工作区及 conflicts 的步骤。
$preview = (& $cli import docs/changes/clade | ConvertFrom-Json).result
$preview.files | Format-Table path,id,sections,sha256
$preview.conflicts
```

确认无误后再执行以下操作。示例目录相对于项目根，路径映射相对于导入目录。`MD-` 后 24 个十六进制字符来自相对路径的 SHA-256。将不同项目放在不同工作区，避免同名模板互相覆盖。

```powershell
& $cli import docs/changes/clade import-1 $preview.digest
& $cli reindex index-1
'{"op":"search","mode":"hybrid","term":"exportFilteredTasks"}' | & $cli query -
$id = ($preview.files | Where-Object path -eq 'knowledge.md').id
@{op='outline';document=@{id=$id;revision=1}} | ConvertTo-Json -Compress | & $cli query -
@{op='read';document=@{id=$id;revision=1};sid='s1'} | ConvertTo-Json -Compress | & $cli query -
```

预演只读。确认时重读目录，按工作区、排序后的相对路径、文档 ID、字节摘要与章节数核验摘要。变更后返回 `preview_changed`，请重新预演并换新请求 ID。导入失败回滚整批；已有 ID 不覆盖。只接受本地可信、导入期间不变的目录，拒绝目录内符号链接及 Windows 重解析点；不是对恶意并发替换文件的沙箱。只读小写 `.md`，单篇非空 UTF-8 ≤64 KiB，最多 64 篇、正文合计 ≤1 MiB、16 层路径、2048 个条目。导入为历史 `note`，忽略文中的批准与完成声明，不产生工作流审批、计划或执行任务。切换之后 PostgreSQL 是唯一写端。

## 编辑、评论和历史

沿用 `clade.m1.v1` 的 JSON 包络、工作区内共享请求 ID 和退出码。`apply FILE|-` 写、`query FILE|-` 读。写入成功或业务拒绝后，相同 ID 返回原结果，变更载荷或重新发起需换 ID。以下每行是一次独立输入。

```jsonl
{"request_id":"note1","command":{"op":"page","id":"N","class":"note","body":"# Export\nCSV tasks\n## Private\nexclude notes"}}
{"request_id":"remark","command":{"op":"comment","document":{"id":"N","revision":1},"sid":"s1","offset":0,"quote":"CSV","message":"哪一页？"}}
{"request_id":"edit","command":{"op":"patch_section","id":"N","base_rev":1,"sid":"s1","body":"filtered CSV tasks\n"}}
{"request_id":"rename","command":{"op":"replace","id":"N","base_rev":2,"body":"# Download\nfiltered CSV tasks\n## Private\nexclude notes","confirm_rewrite":false}}
{"request_id":"back","command":{"op":"restore","id":"N","base_rev":3,"revision":1}}
```

```jsonl
{"op":"outline","document":{"id":"N","revision":3}}
{"op":"read","document":{"id":"N","revision":3},"sid":"s1"}
{"op":"comments","id":"N","after":0}
{"op":"lineage","document":{"id":"N","revision":4}}
{"op":"export","document":{"id":"N","revision":1}}
```

- `outline` 的 `start/body/end/subtree_end` 是原文 UTF-8 半开字节边界。根节点 ATX/Setext 才是章节；`s0` 是序言。读取明确区分原始标题、自有正文和子树。`lineage` 返回上版、恢复来源、类型来源关系、摘要、算法版本、每节映射和退役 sid。`export` 返回原文字符串及 SHA-256，写文件时用 UTF-8 无额外 BOM，不添加换行；导出只作快照。
- 显式补丁仅替换目标节自有正文，子标题前必须保留必要换行。全文替换优先匹配已确认父节下唯一的同级标题，再在相邻锚点间尝试字符二元组 Dice（千分制，至少 600、与次优至少差 100、双向唯一）。不跨未知父节猜测。旧身份从不复用，歧义分新 sid。`offset` 是节内正文的字节偏移；评论核对原句、当前身份和邻近上下文，`needs_location` 或 `deleted` 不自动复活。原文始终按原版本查询，评论每页最多 50 条。
- `replace` 只接受 `page`；`patch_section`、`restore` 还支持未冻结的 M1 设计。设计已生效须先按 M1 `amend` 撤销旧代次。恢复新增一版，不回退版本号。按整篇 `base_rev` 冲突，读新头后重算。全文替换或章节补丁，去除共同前后缀后较长的改变区段超过旧文 60% 时，核对后提供 `confirm_rewrite:true`。这只是编辑确认，不是审批。
- `page.class` 不可变。`note` 为普通 Markdown；`rfc` 必须各有一个正文非空的“非目标”“替代方案”“风险”标题。`plan` 需要“任务”和“验收”，每行格式见下例。任务编号唯一，依赖必须已在前面出现或为 `-`；每项至少有一条编号唯一、包含操作与预期结果的验收。仅校验结构，不判断自然语言的真实性。与 M1 固定流程的 `op:plan` 区分，历史计划不自动成为可执行任务。

```markdown
## 任务
T1: -
T2: T1
## 验收
A1 T1: cargo build => exit 0
A2 T2: cargo run --quiet => clade 0.1.0
```

## 检索、隔离与恢复

`search` 接受 `text`、`vector`、`hybrid`；可加 `"context":{"repository":"tasks","path":"src/tasks/export.rs"}`。`rules` 另列所有路径约束，不受前五条截断；`suspended` 不放行。命中是提示，不是审批。`truncated` 表示还要用 `read` 看完整原文。

- Rust 负责所有业务决策、分块、词项、嵌入、融合及权限。文档头按节和祖先标题切块，以最多约 1200 个 Unicode 标量而非特定模型 token 为预算，长行也不切断 UTF-8 字符。单次重建最多 512 个文档、8704 个章节出现记录（含序言）、8192 块、词项正文合计 8 MiB，超限不切换指针。
- 词项保留代码名并拆分 snake_case、camelCase，中文用单字与二元组。离线 `ri384-cjk2-v1` 以语料块为上下文，用确定性稀疏随机投影学习共现向量，保留小比例词项特征；超过 64 块的高频词不再扩展。不是预训练多语模型，未见词及跨语言推理能力有限。`CLADE_EMBEDDINGS=off` 模拟停用向量，重建拒绝，已有索引退至全文。
- LanceDB 各取 80 个 BM25 与精确余弦候选，按 `1/(60+零基名次)` 融合，短查询及代码名给文本 1.2 倍权重，否则给向量 1.2 倍。回库核验当前头后按文档折叠，提升已生效及相关决定。最多 5 篇，每篇标题路径与摘录分别最多 256、320 个字符。单路失败保留可用分支，未建、过期或整体不可用时用 PostgreSQL 当前头子串匹配；`degraded` 明示原因。
- 修订与目录代次同事务更新。执行 `reindex 新请求ID` 消费这个合并后的重建需求；无隐藏常驻轮询器。锁外写新表，切换前再次核权和比较代次。中断或旧代不会恢复已撤销权限。每次重建尝试回收本工作区最多 8 个非活动旧表，包括超过 10 分钟的未完成表；未发布代保留小型 SQL 墓碑，间隔 10 分钟后可再次清扫迟到的写入。`cleanup_pending` 非零时在后续重建重试。不要共用或复制活动的可写索引卷。
- M2 仍以本机数据库角色为信任边界，不提供多用户登录。可为 `page` 指定不可变 `repository`。设计及其工作流计划按仓库隔离；未指定仓库的笔记、导入和需求是工作区资料。数据库管理员可在 `clade.repository_holds(workspace,repository)` 中插入或删除隔离记录；变更同步使索引过期。隔离期间仅开放获准内容读取及重建，暂停混合范围的写入、工作者、运行详情、导入及审计。不能把该开关当作针对数据库管理员的安全隔离。
- PostgreSQL 与 LanceDB 都使用本机 Docker；Lance 容器无网络和宿主端口。CLI 仅在明确指定 64 位容器 ID 时，经本机 Docker 管道向 SDK 传递词项、向量和序号，返回排名；不启动宿主 Node，测试脚本通过 `CLADE_DOCKER_ENDPOINT` 固定本机端点。拒绝 TCP/SSH 端点，不能将 Docker 权限交给不受信任的执行器。容器重建后刷新 ID。停止使用 `docker compose --profile knowledge down`，不加 `-v`。
- **升级**：停写备份 M1，再执行 `migrate`。事务内按旧版本顺序回填，数据库 `clade.installation.version` 升为 2；响应沿用 M1 包络及 `version:1` 兼容字段，另报 `knowledge_version:2`。失败时整个迁移回滚。升级成功后 M1 在线程序读写均因版本不符被拒，不要混用客户端。**回退**：暂停写入、导出新增原文，另建隔离数据库恢复升级前备份，核对后再切换至原二进制。不要直接删除业务表。丢失派生索引只需重新 `reindex`，无需导入或重放批准。

Rust 新增关闭默认特性的 `comrak` 1.4.0，避免手写 Markdown 语法，升级时需回归字节位置；`sha2` 复用锁文件已有版本。LanceDB 通过 [Dockerfile](../../infra/lance/Dockerfile) 中锁定的本机原生 SDK 和[薄绑定](../../infra/lance/bridge.cjs) 调用，避免把 Arrow、Lance 与原生链接依赖加入 Windows GNU 宿主构建。代价是目前镜像面向 Linux x64 glibc，逐次 Lance 查询需启动 SDK 进程，更新锁文件需重建镜像并重跑三路评测。

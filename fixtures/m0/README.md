# clade.replay.v1 · 冻结契约与测试矩阵

一个 UTF-8 JSON 文件只描述一个运行、一份设计、一份计划、一个仓库和一个 PR。它不是命令队列。`role` 和已检查的合并请求都是模拟输入，不代表可信身份、审批、测试或 CI 证据。重放没有凭据、存储、分发器或真实时钟。

| [RFC §2](../../docs/Clade-Rust-RFC.md) 场景 | 输入 | JSON 输出（为阅读而缩进） |
|---|---|---|
| 当前页方案被修订，A 的交工迟到 | [DES-35@7](csv-r7.json) | [seq 2，stopped，无意图](csv-r7.expected.json) |
| 全部筛选结果，重绑 PLAN-9@2，B 交工，合并成功但丢响应 | [DES-35@8](csv-r8.json) | [seq 5，succeeded，m2](csv-r8.expected.json) |

## 输入与时间

`clade replay FILE [--duplicate INDEX | --delay INDEX TICKS]`。普通文件上限 1 MiB，完整读取，结构校验失败不输出部分报告。字段顺序和空白无关；拒绝重名键、额外字段、用位置数组替代对象或用对象替代角色字符串。此文件契约由 CLI 校验；引擎接收类型化的 `Log`，其 `Deserialize` 不能替代严格文件解析。

选项只影响内存中的一次重放。`INDEX` 是从 0 开始的投递下标，`TICKS` 必须为正；均为十进制 `u64`，超过 `u64` 返回 `usage`。`--duplicate` 在原位再投一次，`--delay` 将该条接收时刻加上 `TICKS`，插到目的时刻所有原有投递之后，不重写 `expected_seq` 或租约。

- `schema` 固定为 `clade.replay.v1`。`manifest` 中 `definition/engine/policy` 均为 1，代表内建、不可切换的规则；`workspace/run` 限定范围，`design/plan` 必须是不同的 `{id, revision}`，`generation` 是设计约束代次，`repository/pr` 固定目标。新设计以新日志表示，不从外部读取“最新版”。
- 字符串 ID 和模拟提交标识精确匹配 `[A-Za-z0-9._-]{1,128}`。`revision/generation/pr/attempt/epoch` 为非零 `u64`。时刻、序号均为 `u64`，从 0 起。收件 `at` 必须非递减，同 tick 按数组顺序处理；不使用设备自述完成时间。空 `events` 得到 `ready`。
- 每次投递含 `at/source/id/role/expected_seq/event`。先按工作区内 `(source,id)` 去重：不比较 `at`，比较角色、预期序号和类型化事件的全部内容。首次拒绝也缓存；冲突不覆盖原结果。新事件先验角色，再比对当前 `seq`，然后检查阶段和具体条件。只有接受才令 `seq` 加一。过时的拒绝不能因重投变成成功。

| `event.kind` | `role` | 字段与接受条件 |
|---|---|---|
| `claim` | `executor` | `attempt,epoch,until`。从 ready 领取，或过期后换代；新尝试和代次必须都增大。租约为 `[at,until)` |
| `submit` | `executor` | `attempt,epoch,design,generation,head`。持有人、尝试、代次、设计版本均匹配且未过期，进入 submitted |
| `merge_requested` | `coordinator` | `target` 含 `action,repository,pr,head`，后面三项须匹配清单与交工；建立动作身份，产生 `merge`，进入 merging 等待回执 |
| `response_lost` | `provider` | `target` 四项须全部相符。进入 reconciling，产生 `check_merge`，没有证据就停在此处，不重发 |
| `confirmed` | `provider` | `target,commit`。等待响应或核对时匹配才记成功；已停止但有待核对动作时只记录 `observed_commit` |
| `invalidate` | `coordinator` | `generation` 高于原代次，立即停止，不允许在本日志中重绑 |
| `cancel` | `coordinator` | 无附加字段，立即停止。与修订相同，若可能已发出合并则转为只核对，不撤销外部事实 |

`state.status` 是最后一次有效转移后的阶段；即使仍显示 `leased`，超过 `until` 也不能交工。`decisions` 每条含 `source,id,seq,outcome`，其中 `seq` 是本次投递处理后的当前序号。`outcome` 是 `"accepted"`、`{"duplicate":原决定下标}` 或 `{"rejected":"拒绝名"}`。`intents` 按产生顺序列出 `seq,command`，并非待发送队列。`pending` 只描述需要核对的单个 `target`，无则为 `null`；刚进入 `merging` 尚未报告超时，不视为已进入核对。

例如对 r8 使用 `--delay 3 3`，超时投递移到同 tick 的 `found` 后面，提前到达的确认因序号超前被拒绝。最后 `seq=4`，状态 `reconciling`，`pending` 为 `{"action":"merge-csv-2","repository":"tasks","pr":12,"head":"h2"}`，不再次合并。

## v1 拒绝和错误

| 事件拒绝名 | 语义 |
|---|---|
| `event_id_conflict` | 同键不同内容 |
| `wrong_role` | 角色与事件不符 |
| `out_of_order` | 预期序号落后或超前 |
| `invalid_transition` | 当前阶段不接受该事件 |
| `lease_busy` / `lease_expired` | 已有有效租约 / 领取或交工已到截止时刻 |
| `stale_attempt` | 旧尝试、代次或持有人不符 |
| `stale_binding` | 设计、约束代次不符或已因修订停止 |
| `target_mismatch` | 动作或合并目标不符 |
| `cancelled` / `already_succeeded` | 已取消 / 已成功，不能再推进 |

退出 0：stdout 一行报告，含事件拒绝也不算进程失败。退出 2：stdout 为空，stderr 一行，例如 `{"error":"invalid_injection","schema":"clade.replay.v1"}`。错误名：`usage`（含延迟 0）、`read_failed`、`input_too_large`、`invalid_log`（结构、字段、角色或值不合法）、`unsupported_version`（结构可解析但版本不支持）、`invalid_manifest`（设计和计划同 ID）、`clock_regression`、`invalid_injection`（下标越界或时刻加法溢出）。写输出流失败退出 1。v1 不兼容改动需新版本和独立样例，不覆盖既有样例。

## M0 验收矩阵

| 项目 | 覆盖和断言 | 入口 |
|---|---|---|
| A1 / A5 | 无参输出、两份完整报告、同输入两次逐字节相同、参数与文件读入边界、错误通道 | [CLI 进程测试](../../tests/cli.rs) |
| A2 / A3，T03 模拟部分 | 版本固定，未知版拒绝；逐条重复、缓存拒绝、改载荷冲突、不同来源不互相去重 | [重放测试](../../crates/engine/tests/replay.rs) |
| A2 / A3，T05、T06 模拟部分 | 修订前后、旧持有人、租约截止、双增换代、延迟同 tick、乱序、时钟回退、取消前后、错误目标和拒绝名 | 同上及两份 CSV 样例 |
| A4，T09 模拟部分 | 假远端生效后丢响应，未知停留，核对匹配后仅补记；合并调用和真实模拟效果各一次 | [假提供方](../../crates/engine/tests/provider.rs) |
| A4 并发试验 | 两个 PostgreSQL 会话真实锁等待，交换胜者、首人回滚；运行序号、收件、尝试、代次、动作和目标唯一性，跨工作区同名可用 | [独立命令](../../README.md)、[隔离轨迹](../../tests/postgres/advance.out) |

数据库试验仅模拟单步骤认领：条件更新与成功认领记录同事务，未建正式收件箱或发件箱。收件键探针分别验证同工作区不同来源可用相同事件 ID、同来源跨运行不能重复登记。`merge_keys` 针对 M0 单次合并目标，不是通用发布或重发策略。未测试多版本解释器热升级、真实身份、跨进程恢复或实际外部合并。

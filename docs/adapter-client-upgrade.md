# tetris-ai-cli 适配指南 · Adapter Protocol 3.6.4

适用于从 3.6.0 至 3.6.3 升级到 3.6.4。本文给出下游审查标准，尚未检查 tetris-ai-cli 的代码或运行结果。

**从 3.6.3 升级**：优先检查以下边界。

- 发送时记录当前连接已收到的观察和游戏 ACK 的最大完成步。该请求的 `applied_step` 或 `decision_step` 必须更大。判定本身不证明该步已完成。允许并发请求同一步完成，也允许观察先于回执到达。
- 检查观察步号不回退、同一步哈希一致，再覆盖旧帧。非 playable 时 `active` 可省略或为 null，`active_id` 只可按协商规则省略，不能为 null。
- JSON 连接的 welcome 必须声明 `json`。比较完整的能力并集，选择支持的模式，忽略未知扩展名。旧版封闭枚举可能拒绝扩展名。控制权以实际分配或成功 claim 为准。
- 仅 `precondition_failed` 携带 `decision_step` 和 `reason`，两者均必需。错误不能携带成功结果字段，重试等待时间必须为正。参见[错误样本](../protocol/adapter/conformance/errors.jsonl)。
- 在线 `determinism` 比较相同规则集下的检查点。出现差异时，按相同逻辑步和输入顺序回放验证。

**从 3.6.2 升级**：优先核对以下变化。

- 检查 place 序列化。嵌套的 `precondition`、`include_before`、`actions`、`restart` 或 `use_hold` 现在会触发 `invalid_command` 并消耗序号。正确字段为 `useHold`。需要守卫时使用 action，其他扩展名仍可保留。
- 先处理唯一的 welcome，再接收观察。角色必须与控制者 ID 一致。协商守卫或执行前姿态后，每份观察都必须含 `active_id`。哈希在 JSON 解码后检查长度及字符集。
- 成功 ACK 的 `before` 必须符合请求和守卫。已收到的同一步哈希冲突不能被更新的快照掩盖。重启时不要重置会话步骤。即使收到未知消息类型的拒绝，也应换用更大的请求序号。
- 在线工具改用与离线相同的 Schema。回归测试覆盖 `score=false`、`level=1.0`、`timers.drop_ms=false`、`events=[{}]` 及非法 `next_queue` 元素。

**从 3.6.1 升级**：优先复核以下两项，已有的守卫和恢复流程不变。

- 在线校验器现在检查 ACK 的 `before` 和观察帧的活动块。身份字段按 u32 校验，坐标按 i8 校验。仅当动作请求指定 `include_before=true` 时，成功 ACK 才必须包含 `before`，其中 `active` 不可省略，允许显式 `null`。非空时检查方块种类、朝向和两个坐标。用原始报文测试 `x=3.0` 与 `y=false`，两者均应被拒绝。
- 版本号按 SemVer 文本判断，核心数字段不受 u64 上限约束。兼容性判断应接受 `3.6.18446744073709551616`，拒绝核心数字段的前导零及版本号末尾的换行。构建元数据允许前导零，例如 `3.6.4+build.007`。可直接使用 [版本样本][versions]。固定版本实验仍可要求精确匹配。

**升级判断**：3.6.4 保留现有消息结构、错误码和能力开关。已正确实现 3.6.0 的客户端通常只需核对版本策略、解析器和状态机假设。优先排查会导致拒绝连接、误判命令成功或复用旧计划的情况。若客户端仍基于 3.5 或更早版本，还需按 [变更记录][changes] 补查中间版本。

## 1. 按客户端执行路径审查

| 检查位置 | 3.6.4 的处理要求 | 常见失败表现 |
| --- | --- | --- |
| 握手与版本 | hello 声明客户端实际实现的版本。解析 welcome 的 SemVer，拒绝不兼容主版本。通用客户端按所需能力接入兼容的 3.x。固定实验可另行锁定版本和 `ruleset_id` | 只接受字符串 `3.6.0`，服务端补丁升级后无法连接 |
| 能力协商 | 发送前检查 `command_modes`。仅支持 action 的服务端合法。纯观察仍须在 hello 中填写 `requested.command_mode` 作为偏好，但不要求服务端支持该模式。`promotion_order` 是非空策略字符串，`features` 是 `features_always` 与 `features_optional` 的并集，比较时忽略顺序 | 要求数组固定长度、顺序或固定提升策略 |
| JSON 编解码 | 整数用十进制整数标记，保留完整 u64。对象成员名解转义后必须唯一。在转换为字典、浮点数或重新序列化之前检查 | `1.0` 被转成 `1`，重复守卫字段被覆盖，大序号失真 |
| 请求关联 | ACK 的 `seq == correlation_seq == 请求序号`。游戏 ACK 同时含 `applied_step` 和 `state_hash`，控制 ACK 两者都没有。哈希是 16 位小写十六进制字符串 | 错配在途请求，或将 claim 成功当成游戏推进 |
| 观察与重规划 | 接受完整快照跳帧。观察序号独立于请求序号。相同步才核对 ACK 与观察哈希，更新的快照无需复现旧哈希 | 等待已被合并的精确帧，或因后续状态变化误报不同步 |

`snapshot_required` 保留用于兼容，当前参考服务端不发送它。不要依赖该错误来启动刷新。若直接依赖上游 Rust crate，还需核对 ACK 构造函数减少的序号参数、`formats` 和 `command_modes` 改为 `Vec`、提升策略改为字符串及 `ActionGuard::height()`。纯 TCP 客户端无需迁移这些 Rust 接口。

## 2. 动作守卫与恢复流程

以下机制沿用 3.6.0。只有服务端声明相应能力后才能启用，缺失视为不支持。

- `action_precondition` 保护 `episode_id + active_id`。同一 episode 内，即使暂存交换的两个方块种类相同，`active_id` 也必须变化。不能用 `piece_id` 或相同的 `state_hash` 替代身份检查。
- `action_y_range` 依赖 `action_precondition`。闭区间端点为有符号 8 位整数，满足 `min <= max`，与精确 `y` 互斥。由客户端证明整个动作组在区间内都安全。仅缺区间能力时，可退回已确认安全的精确行。若连守卫能力也缺失，应停止依赖守卫的操作，禁止静默移除约束。
- `include_before` 独立协商。请求后从成功 ACK 的 `before` 读取执行前姿态。没有活动块时，`before.active` 为 `null`。整组只检查一次守卫，ACK 不保证每个动作都改变了状态。
- 收到 `precondition_failed` 后停止旧计划，记录 `reason`，以 `decision_step` 为刷新下界。未知原因仍按拒绝处理。不要解析错误文本，也不要自动重发。重连或 episode 变化时丢弃旧计划。

**验收示例**：请求 18 在步骤 103 被拒绝。丢弃步骤 101 的观察。若同一会话缓存的最新完整快照位于步骤 105，立即用它重新检查 episode、活动实例、姿态和可玩性。只有在没有满足 `logical_step >= 103` 的快照时才需要等待。新请求使用更大的序号。非订阅连接不会自动收到刷新，超时或断线后重新建立流式基线。

## 3. Restart 与 place

**训练重启**：建议单独发送带种子的 restart。收到成功 ACK 后，使用新 episode、目标 seed、可玩且步骤不早于 `applied_step` 的完整观察建立基线。观察可能先于 ACK 到达，应保留最新快照。若目标 episode 已被后续重启替代，停止该轮初始化。

- `["restart","pause"]` 可以成功并产生暂停快照。无需等待中间可玩帧。
- `["restart","restart"]` 中指定的种子仅供第一次重启使用。第二次按服务端未指定种子的策略执行，最终种子不保证等于输入值。
- place 使用方块原点 x，先按需 hold，再到达目标旋转和横坐标，最后硬降锁定。失败回滚本次放置的全部影响，同一步的其他命令和 tick 仍可改变最终状态。
- [参考实现][profile] 先旋转再平移。需要先平移再旋转的目标可能返回 `invalid_place`。下游应重新规划，避免据此断言所有合法路径均不可达。

## 4. 最小验收矩阵

| 输入或场景 | 预期结果 |
| --- | --- |
| 3.6.0 至 3.6.3 客户端连接 3.6.4 服务端，所需能力齐全 | 通用模式正常握手。固定版本策略单独报告 |
| 仅声明 place，客户端请求 action | 发送前报告缺少能力，线上无 action 命令。观察仍可用 |
| 握手序号为 `1.0`、`1e0`，或坐标为 `-0`、布尔值 | 编码检查拒绝。另用 command 或 control 验证最大 u64 序号可无损往返，握手序号固定为整数 1 |
| 同一守卫内出现 `"y"` 和 `"\u0079"` | 有效信封下返回 `invalid_command`，消耗请求序号，不带 `reason` 或 `decision_step` |
| ACK 两个序号不等、缺少时间戳、哈希为数字 | 拒绝异常回复，不结算为成功 |
| 守卫失配、观察跳帧、先观察后错误 | 按步骤下界重新决策，不重放旧组 |
| 混合重启、连续重启、hold 后放置失败 | 满足第 3 节。核对最终状态时隔离 tick 与其他输入 |

优先用下游自己的编解码器读取 [握手样本][welcomes]、[原始报文][raw] 和 [命令样本][commands]。两份 JSONL 样本逐行提取 `message`，将校验结果与 `valid` 比较。TSV 原始报文按首个制表符分割，右侧原文直接送入解析器。再用下游真实入口验证握手、控制权、重启、守卫拒绝和恢复。记录客户端提交、服务端提交、规则集、seed、失败原始帧及预期与实际差异。

## 5. 上游对照测试

在 tui-tetris 仓库确认 `protocol/adapter/VERSION` 为 `3.6.4` 后执行。终端 A 启动独立测试实例。

```bash
TETRIS_AI_DISABLED=0 TETRIS_AI_HOST=127.0.0.1 TETRIS_AI_PORT=7777 cargo run --locked -- headless --seed 7
```

终端 B 运行协议自检。两个校验器共用 jsonschema 4.18 至 4.x，缺少依赖时可通过 uv 运行。测试会取得控制权并重启游戏，请与下游联调分开运行。

```bash
uv run protocol/adapter/conformance/check_schema.py
uv run protocol/adapter/conformance/test_client.py
python3 scripts/adapter_verify.py all --host 127.0.0.1 --port 7777 --pieces 8
```

`--pieces 8` 表示每轮最多执行 8 次硬降，初始快照另计，游戏结束可提前停止。只含合法报文的 JSON Lines 抓包可作为路径参数传给 `check_schema.py`。普通 Draft 7 校验不足以检查数字原文、重复键或所有跨字段约束。上游自检通过后，仍需单独给出下游验收结果。

以 [协议规范][spec]、[Schema][schema] 和 [TCP 传输约定][tcp] 为准。

[changes]: ../protocol/adapter/CHANGELOG.md
[spec]: ../protocol/adapter/SPEC.md
[schema]: ../protocol/adapter/schema.json
[tcp]: ../protocol/adapter/profiles/tcp-json-lines.md
[welcomes]: ../protocol/adapter/conformance/welcomes.jsonl
[raw]: ../protocol/adapter/conformance/integer-frames.tsv
[commands]: ../protocol/adapter/conformance/commands.jsonl
[profile]: ./adapter-tui-tetris.md
[versions]: ../protocol/adapter/conformance/versions.jsonl

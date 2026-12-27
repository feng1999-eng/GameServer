# wire · 控制消息与转发头

以[联机协议](../../protocols/v1.md)和[字段定义](../../protocols/control.proto)为契约。[Rust 实现](../../src/wire.rs) 手写 prost 标注，[C# 客户端](../../sdk/Unity/RelayClient.cs) 和 [Node 测试](../../tests/smoke.mjs) 也分别实现解析。只改 proto 文件不会更新其他三处。

## 收发边界

Hello 解码前由网关剥掉控制前缀。Welcome.frame 分配带前导零的缓冲区。proto3 省略零值，房主座位缺省为 0。缺少 reserved_mask 时旧服占位未知，不能按空房处理。消息结构禁止自动调试输出凭据。

recipients 输入完整帧、真实座位、房间代次和容量。先查总长 13～16384，再查预留位、来源和小端 epoch，最后按 kind 和 to 得到目标位图。客人只能向房主发输入，房主只能向合法客席单发或广播状态与事件。Hub 再与在线位图求交。序号和正文语义归游戏。

## 演进步骤

先写字段编号、缺省值、长度上限和旧端遇到新字段的行为。保留旧编号。更新 Rust 和两种客户端解析器的测试向量，覆盖省略字段、截断、错端序、伪造座位和过期代次。Node 测试对标签有白名单，增加字段要同时更新。若旧端无法兼容，先明确拒绝或分版本部署。

执行 `cargo test --locked wire::tests`，随后运行 [README](../../README.md) 中的 Node 与 Mono 用例。游戏正文增加字段通常只改宿主协议。

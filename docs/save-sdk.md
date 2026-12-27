# 原生 C# 个人存档

把 [SaveClient.cs](../sdk/Unity/SaveClient.cs) 放到目标游戏的网络适配层，引用 `System.Net.Http`。命名空间为 `GameServer`。SDK 只传输二进制数据，游戏负责序列化、格式迁移、冲突合并和本地副本。它可以独立于房间和 UnityEngine 使用。接口细节见[私人存档协议](saves.md)。

## 配置与身份

- 每套服务和游戏 ID 复用一个 `SaveClient`，在应用退出或切换服务后释放。构造器接收由应用配置的可信 HTTPS 源站，例如 `https://games.example.com`。去掉联机地址里的 `/ws`，使用 HTTPS。回环开发可用 `http://127.0.0.1:17890`。
- 客户端拒绝重定向、路径、凭证、查询串和片段，关闭 Cookie 和代理，使用运行时默认的 TLS 证书校验。不要直接使用邀请链接传来的源站。调用方负责确认目标属于自己的服务。
- 首次创建玩家身份时，调用一次 `SaveClient.NewSaveKey()`。把返回的 64 位小写十六进制字符串放到系统保护的凭据存储中，例如 iOS 钥匙串。后续读档和写档都使用同一密钥。不要在首次读取失败时自动换密钥，换机前须安全迁移。不同游戏可使用独立的密钥。
- SDK 不写入磁盘、PlayerPrefs、日志或默认请求头。每次请求传入个人密钥 `saveKey` 和服务器通行码 `access`。本机无通行码时可省略后者。运行中这些字符串会暂留在托管内存，SDK 不提供凭据存储或找回服务。

## 最小调用

下面的 `origin`、`gameId`、`saveKey`、`access`、`token` 和 `payload` 由应用提供。使用异步调用，避免在 Unity 主线程阻塞等待。

```csharp
using GameServer;

// 初始化，应用退出时调用 client.Dispose()
var client = new SaveClient(origin, gameId);
var read = await client.LoadAsync(0, saveKey, access, token);

// 仅在确认游戏已登记且确实要创建首档时使用修订号 0
if (read.Status == SaveStatus.NotFound)
{
    var pending = new SaveWrite(slot: 0, expectedRevision: 0, data: payload, formatVersion: 1);
    var ack = await client.StoreAsync(pending, saveKey, access, token);
    // 保存 pending，直到明确收到成功回执或已处理冲突
}
```

读档成功后先检查 `read.FormatVersion` 再解析 `read.Data`。玩家确认新的进度时，用上次成功读到的修订号构造写入。应用必须在首次调用前保留待提交操作，以处理取消、网络故障或意外关闭。

```csharp
var pending = new SaveWrite(0, read.Revision, payload, formatVersion: 1);
var ack = await client.StoreAsync(pending, saveKey, access, token);
if (ack.Status == SaveStatus.Conflict)
{
    long currentRevision = ack.Revision;
    var remote = await client.LoadAsync(0, saveKey, access, token);
    // 同时保留 pending.CopyData() 和最新 remote，完成合并后创建新操作
}
```

## 结果与重试

| 状态或异常 | 应用处理 |
|---|---|
| `Success` | 读取时取得正文，写入时取得这次操作的修订号与格式版本。迟到的回执可能早于本地已知版本，不能降低修订号 |
| `NotFound` | 确认游戏已登记、凭据和槽号正确，再决定是否创建首档 |
| `Conflict` | `Revision` 给出服务端当前修订号。重新读取远端版本，提示玩家选择或合并，禁止盲目覆盖 |
| `Busy`、`StorageUnavailable`、`Timeout`、`TransportError` | `Retryable` 为真，保留原操作，稍后继续 |
| `Unauthorized`、`BadRequest`、`TooLarge`、`Capacity` | 分别检查凭据、请求参数、正文长度和服务端容量 |
| `RedirectRejected`、`InvalidResponse`、`UnexpectedStatus` | 检查受信任源站、反向代理和协议版本。可查看 `HttpStatus`，无 HTTP 响应时为 0 |
| `ArgumentException` 及子类 | 本地参数不合法。支持槽 0～7、1～262144 字节正文、正 32 位无符号格式版本 |
| `OperationCanceledException` | 调用方取消。已发出的写入仍可能提交，保留原操作再核对 |

每次 HTTP 尝试超时 30 秒。默认遇到可重试的错误最多再试两次，分别等待 0.5 秒和 1 秒。构造器 `maxRetries` 可选 0～3，第三次额外等待 2 秒。可传 `CancellationToken` 限制整次调用的等待时间。额外重试应由游戏延迟调度，避免逐帧提交。

`SaveWrite` 在构造时复制正文并生成请求 ID。对同一次提交，使用相同源站、游戏、玩家和同一个 `pending` 再调用 `StoreAsync`。如需跨进程恢复，应用应保护并保存待提交记录，包含身份关联、游戏、槽号、预期修订号、格式版本、`RequestId` 和 `CopyData()` 的原始字节。恢复时通过构造器的 `requestId` 参数还原。服务器每槽保留最近 8 次写入的回执。修改任何内容后应创建全新操作。

## 本地验收

在 GameServer 目录执行 `bash tests/save-mono.sh`。依赖已缓存的 Rust 依赖、Python 3 和 Unity 6 附带的 Mono 与 Roslyn。可用 `UNITY_SCRIPTING` 指向 Unity 的 `Contents/Resources/Scripting` 目录。

[执行脚本](../tests/save-mono.sh) 始终创建随机回环端口、一次性通行码和临时 SQLite 文件，不使用部署环境中的地址或凭据。[C# 测试](../tests/SaveSmoke.cs) 覆盖真实读写、二进制边界、身份与游戏隔离、冲突、旧回执、取消和重试。辅助回环服务模拟重定向、错误响应和限流，并在真实服务提交第一次写入后向客户端返回 503，以核对重试只产生一版存档。此流程不验证公网 TLS、移动端真机和 IL2CPP。

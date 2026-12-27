# Unity SDK · 原生客户端边界

[RelayClient](../../sdk/Unity/RelayClient.cs) 使用 NinjaReel.App 命名空间，[SaveClient](../../sdk/Unity/SaveClient.cs) 使用 GameServer。两者互不依赖。只接存档时参考[存档 SDK](../save-sdk.md)。网页需要浏览器适配，不能把原生 Mono 测试当作 WebGL 验收。

## 联机生命周期

- 一个实例一次 Connect。先订阅 Changed、Packet，在游戏线程每帧 Pump。URL 留空可能读取 Mac 本机配置，本地测试明确传回环地址。初始化后由后台线程读写，主线程根据 Connected、Seat、Mask、ReservedMask 更新界面。
- Pump 每次最多分发 12 条。后台积压到 512 时可能终止连接，客户端需处理挂起提示。发送队列达到 64 条会中止该连接。Send 在未连接时直接返回，不能用返回作为业务确认。
- 首次连接重试窗口 15 秒，建立后断线重试窗口 55 秒，重试间隔约 1.2 秒。单次初始期限 10 秒，Welcome 后接收期限 25 秒。网络故障或 BUSY 可以重试，其他明确错误回到 UI 处理。服务端保座从实际掉线检测起计，客户端重试不保证成功。
- Packet 只提供 kind、from 和正文。需要操作去重时在正文内定义操作 ID。恢复后先接收完整状态，确认当前局和版本再应用增量。Dispose 尽力通知显退，进程被杀时仍依赖服务端过期机制。

## 修改与测试

网络对象的取消、事件解绑、切房和重复回调要一起测试。SDK 不持有游戏对象或规则。执行 [C# 联机冒烟](../../tests/UnitySmoke.cs) 与 [存档冒烟](../../tests/SaveSmoke.cs) 对应脚本。宿主另验主线程卡顿、前后台切换、IL2CPP 和目标设备网络。

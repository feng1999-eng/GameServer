# deploy · 发布、路由与运维边界

[入口配置](../../deploy/Caddyfile) 分离两个回环上游。443 上的 /ws、/healthz、/v1/saves/* 到 17890。/mj 和 /mj/* 到 17910 的独立麻将适配器。其他路径返回 404。不要把 /metrics 加入代理。游戏名单中的 mahjong 与网页路径各有职责，加入名单不会创建网页服务。

| 环节 | 文件 | 检查 |
|---|---|---|
| 构建 | [build-linux.sh](../../deploy/build-linux.sh) | 区分 Mac 本地二进制与 x86_64 Linux 目标 |
| 安装与切换 | [publish.sh](../../deploy/publish.sh)、[install.sh](../../deploy/install.sh)、[activate.sh](../../deploy/activate.sh) | 检查当前版本、配置兼容、备份和活跃连接 |
| 进程 | [game-relay.service](../../deploy/game-relay.service)、[game-tls.service](../../deploy/game-tls.service) | 非特权用户、数据路径、监听、证书状态和内存预算 |
| 备份 | [backup.py](../../deploy/backup.py)、[timer](../../deploy/game-backup.timer) | 成功时间、可读性、独立恢复演练 |
| 巡检 | [check.sh](../../deploy/check.sh) | TLS、健康检查、拒绝路径，另做客户端业务验证 |

部署操作由一名维护者执行。变更共享代理前核对两个上游，特别检查回退版本是否保留麻将路径。重启会丢失房间，连接为零时仍可能有离线保留房，需检查占位与维护窗口。验收失败保留证据，按[运维手册](../运维手册.md)回退并复测，不能擅自覆盖数据库。

#!/bin/bash
# Start manually on macOS. Only a game invitation goes to the clipboard.
set -euo pipefail
echo "将复制联机地址和共用游戏通行码。仅发给信任的朋友，切勿公开。"
echo "按回车复制，按 Ctrl+C 取消。"
read -r _
/usr/bin/python3 - <<'PY' | /usr/bin/pbcopy
import json, pathlib, re
f=pathlib.Path.home() / "Library/Application Support/GameServer/client.json"
obj=json.loads(f.read_text())
if not re.fullmatch("wss://[0-9.]+/ws", obj["url"]) or not re.fullmatch("[a-f0-9]{64}", obj["access"]):
    raise SystemExit("本机联机配置不符合邀请格式")
print("打开同一版游戏，点「双人联机」→「连接设置」，将下面两行分别填入服务地址和通行码。")
print(obj["url"])
print(obj["access"])
print("填好后，输入我另发的 6 位房间码，点「加入房间」。请勿转发通行码。")
PY
echo "游戏邀请已复制，请在私聊粘贴。发完后可复制其他文字以覆盖剪贴板。"

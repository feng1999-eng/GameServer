#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
u="${UNITY_SCRIPTING:-/Applications/Unity/Unity-6000.3.27f2/Unity.app/Contents/Resources/Scripting}"
d=$(mktemp -d)
trap 'rm -f "$d/room.exe"; rmdir "$d"' EXIT
m="$u/MonoBleedingEdge/lib/mono/4.5"
"$u/NetCoreRuntime/dotnet" "$u/DotNetSdkRoslyn/csc.dll" -nologo -nostdlib -r:"$m/mscorlib.dll" -r:"$m/System.dll" -r:"$m/System.Core.dll" -r:"$u/Managed/UnityEngine/UnityEngine.JSONSerializeModule.dll" -r:"$m/Facades/netstandard.dll" -out:"$d/room.exe" sdk/Unity/RelayClient.cs "${1:-tests/UnitySmoke.cs}"
MONO_PATH="$u/Managed/UnityEngine" "$u/MonoBleedingEdge/bin/mono" "$d/room.exe"

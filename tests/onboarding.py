"""Exercise registry validation and the exact two-client example from the guide."""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DRIVER = """
class Demo {
    static void Main() {
        using (var host = new GardenProbe())
        using (var guest = new GardenProbe()) {
            host.Start("");
            bool joined = false, sent = false;
            var timer = System.Diagnostics.Stopwatch.StartNew();
            while (!guest.Received) {
                if (timer.ElapsedMilliseconds > 10000)
                    throw new System.Exception("GardenProbe timeout");
                host.Tick();
                guest.Tick();
                if (!joined && host.Code.Length == 6) {
                    guest.Start(host.Code);
                    joined = true;
                }
                if (!sent && host.Ready && guest.Ready) {
                    guest.Probe();
                    sent = true;
                }
                System.Threading.Thread.Sleep(3);
            }
        }
        System.Threading.Thread.Sleep(500);
        System.Console.WriteLine("PASS GardenProbe from Markdown");
    }
}
"""


def run(directory):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GS_")}
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version=1"],
        cwd=ROOT, env=env)
    binary = Path(json.loads(metadata)["target_directory"]) / "debug/game-relay"
    config = directory / "games.toml"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])
    env.update(GS_DB=":memory:", GS_CONFIG=str(config), GS_PORT=port)

    def rejected(expected, **overrides):
        result = subprocess.run([binary], env=dict(env, **overrides), cwd=ROOT,
                                capture_output=True, timeout=4)
        if result.returncode != 1 or expected not in result.stderr:
            raise RuntimeError("unexpected configuration validation result")

    for entry in ("", "A=2", "a=1", "a=5"):
        config.write_text("[games]\n" + entry, encoding="utf-8")
        rejected(b"invalid game registry")
    config.write_text("other=1\n[games]\na=2", encoding="utf-8")
    rejected(b"unknown field")
    config.write_text((ROOT / "config/games.toml").read_text(encoding="utf-8")
                      + "\ngarden-demo = 2\n", encoding="utf-8")
    for value in ("0", "", "65536"):
        rejected(b"invalid GS_METRICS_PORT", GS_METRICS_PORT=value)
    rejected(b"AddrInUse", GS_METRICS_PORT=port)
    print("PASS 5 registry and 4 monitoring configuration rejections", flush=True)

    guide = (ROOT / "docs/新游戏接入.md").read_text(encoding="utf-8")
    snippet = guide.split("```csharp", 1)[1].split("```", 1)[0]
    address = "ws://127.0.0.1:17890/ws"
    if snippet.count(address) != 1:
        raise RuntimeError("review example endpoint before running")
    demo = directory / "demo.cs"
    demo.write_text(snippet.replace(address, f"ws://127.0.0.1:{port}/ws") + DRIVER,
                    encoding="utf-8")
    service = subprocess.Popen([binary], env=env, cwd=ROOT)
    try:
        subprocess.run(["bash", "tests/mono.sh", demo], cwd=ROOT, env=env,
                       check=True, timeout=30)
    finally:
        service.terminate()
        service.wait(timeout=5)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp))

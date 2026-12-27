#!/bin/bash
# Always use a local temporary database and a new access token. No deployment settings.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
unset GS_URL GS_ACCESS GS_PRIVATE GS_CONFIG GS_DB GS_PORT GS_METRICS_PORT
cargo build --locked --offline --quiet
exec python3 - <<'PY'
import contextlib, http.client, http.server, json, os, pathlib, secrets, socket, subprocess, tempfile, threading, time

root = pathlib.Path.cwd()
u = pathlib.Path(os.getenv("UNITY_SCRIPTING", "/Applications/Unity/Unity-6000.3.27f2/Unity.app/Contents/Resources/Scripting"))
mono = u / "MonoBleedingEdge"
refs = mono / "lib/mono/4.5"
metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version=1"]))
binary = pathlib.Path(metadata["target_directory"]) / "debug/game-relay"
host = "127.0.0.1"
counts = {"redirected": 0, "busy": 0, "puts": 0}

class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, **headers):
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name, value)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        if self.path == "/v1/saves/peerlab/0":
            self.reply(307, Location="/unexpected")
        elif self.path == "/v1/saves/peerlab/1":
            self.reply(200)
        elif self.path == "/v1/saves/peerlab/2":
            self.reply(404)
        elif self.path == "/v1/saves/peerlab/3":
            counts["busy"] += 1
            self.reply(429)
        else:
            counts["redirected"] += 1
            self.reply(400)

    def do_PUT(self):
        # Commit both attempts on the real local server, replace only the first ACK.
        if self.path != "/v1/saves/peerlab/7":
            return self.reply(400)
        counts["puts"] += 1
        headers = {k: self.headers[k] for k in ["Authorization", "X-Save-Key",
                   "X-Request-ID", "X-Format-Version", "X-Expected-Revision"]}
        data = self.rfile.read(int(self.headers["Content-Length"]))
        with contextlib.closing(http.client.HTTPConnection(host, port, timeout=5)) as upstream:
            upstream.request("PUT", self.path, data, headers)
            result = upstream.getresponse()
            result.read()
            if result.status != 200:
                return self.reply(result.status)
            if counts["puts"] == 1:
                return self.reply(503)
            self.reply(200, **{h: result.getheader(h) for h in ["X-Revision", "X-Format-Version"]})

with tempfile.TemporaryDirectory(prefix="save-mono-") as directory:
    d = pathlib.Path(directory)
    exe = d / "save.exe"
    subprocess.run([u/"NetCoreRuntime/dotnet", u/"DotNetSdkRoslyn/csc.dll", "-nologo", "-nostdlib",
                    "-warnaserror+", "-langversion:7.3",
                    *["-r:" + str(refs/(name + ".dll")) for name in ("mscorlib", "System", "System.Core", "System.Net.Http")],
                    "-out:" + str(exe), "sdk/Unity/SaveClient.cs", "tests/SaveSmoke.cs"], check=True)
    with socket.socket() as sock:
        sock.bind((host, 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, GS_ACCESS=secrets.token_hex(32), GS_PRIVATE="1", GS_PORT=str(port),
               GS_CONFIG=str(root/"config/games.toml"), GS_DB=str(d/"smoke.db"))
    with http.server.HTTPServer((host, 0), Fixture) as fixture:
        threading.Thread(target=fixture.serve_forever, daemon=True).start()
        server = subprocess.Popen([binary], cwd=d, env=env)
        try:
            for _ in range(100):
                if server.poll() is not None:
                    raise SystemExit("Local game server exited before startup")
                if (d/"smoke.db").is_file():
                    try:
                        with socket.create_connection((host, port), timeout=.15):
                            break
                    except OSError:
                        pass
                time.sleep(.05)
            else:
                raise SystemExit("Temporary game server did not start")
            subprocess.run([mono/"bin/mono", exe, str(port), str(fixture.server_port)],
                           cwd=d, env=env, timeout=45, check=True)
            if counts != {"redirected": 0, "busy": 2, "puts": 2}:
                raise SystemExit("Unexpected number of requests")
        finally:
            if server.poll() is None:
                server.terminate()
                server.wait(timeout=5)
            fixture.shutdown()
PY

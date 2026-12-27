using System;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using GameServer;

// tests/save-mono.sh passes only the ports of its temporary loopback servers.
static class SaveSmoke
{
    static int Main(string[] args)
    {
        try
        {
            Run(int.Parse(args[0]), int.Parse(args[1])).GetAwaiter().GetResult();
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine("Save smoke failed: " + ex.GetType().Name);
            return 1;
        }
    }

    static void Check(bool ok, string label)
    {
        if (ok) return;
        Console.Error.WriteLine("Failed assertion: " + label);
        throw new InvalidOperationException();
    }

    static void Reject(Action action, string label)
    {
        try { action(); }
        catch (ArgumentException) { return; }
        Check(false, label);
    }

    static async Task Run(int port, int testPort)
    {
        string origin = "http://127.0.0.1:" + port;
        string fixture = "http://127.0.0.1:" + testPort;
        string access = Environment.GetEnvironmentVariable("GS_ACCESS");
        string key = SaveClient.NewSaveKey(), second = SaveClient.NewSaveKey();
        Check(key.Length == 64 && key != second, "distinct keys");
        foreach (string value in new[] { "http://example.invalid", "https://user@example.invalid",
            "https://example.invalid/?x", "https://example.invalid/#x", "https://example.invalid/ws",
            "https://example.invalid/sub/..", "https://example.invalid//", "http://127.1",
            "file:///tmp", "wss://example.invalid",
            "http://127.0.0.1.example.invalid", "https://example.invalid\\other" })
            Reject(() => new SaveClient(value, "peerlab").Dispose(), "origin validation");
        Reject(() => new SaveClient(origin, "bad/game").Dispose(), "game ID");
        Reject(() => new SaveWrite(8, 0, new byte[1]), "slot");
        Reject(() => new SaveWrite(1, -1, new byte[1]), "revision");
        Reject(() => new SaveWrite(1, 1, new byte[1], 0), "format");
        Reject(() => new SaveWrite(1, 1, new byte[0]), "empty body");
        Reject(() => new SaveWrite(1, 1, new byte[SaveClient.MaxBytes + 1]), "large body");
        Reject(() => new SaveWrite(1, 1, new byte[1], 1, new string('A', 32)), "request ID");
        // Constructor validation does not connect to the origin.
        using (new SaveClient("https://example.invalid:443/", "peerlab")) { }
        using (new SaveClient("http://[::1]:17890", "peerlab")) { }
        Console.WriteLine("PASS origin and write validation");

        using (var a = new SaveClient(origin, "peerlab"))
        using (var b = new SaveClient(origin + "/", "ninjareel"))
        using (var probe = new SaveClient(fixture, "peerlab", 1))
        {
            var denied = await a.LoadAsync(0, key, second);
            Check(denied.Status == SaveStatus.Unauthorized && !denied.Retryable, "authorization");
            Check((await a.LoadAsync(0, key, access)).Status == SaveStatus.NotFound, "missing slot");
            var original = new byte[] { 0, 255, 126, 2 };
            var first = new SaveWrite(0, 0, original, uint.MaxValue);
            original[0] = 90;
            first.CopyData()[1] = 0;
            var ack = await a.StoreAsync(first, key, access);
            Check(ack.Status == SaveStatus.Success && ack.Revision == 1 &&
                ack.FormatVersion == uint.MaxValue && ack.Data == null, "create");
            var loaded = await a.LoadAsync(0, key, access);
            Check(loaded.Status == SaveStatus.Success && loaded.FormatVersion == uint.MaxValue &&
                loaded.Data.SequenceEqual(new byte[] { 0, 255, 126, 2 }), "binary data and immutable copy");
            Check((await b.LoadAsync(0, key, access)).Status == SaveStatus.NotFound, "game isolation");
            Check((await a.LoadAsync(0, second, access)).Status == SaveStatus.NotFound, "owner isolation");
            Check((await a.LoadAsync(1, key, access)).Status == SaveStatus.NotFound, "slot isolation");
            Check((await a.LoadAsync(0, key)).Status == SaveStatus.Unauthorized, "no retained access");
            try
            {
                await a.LoadAsync(0, "invalid", access);
                Check(false, "invalid save key");
            }
            catch (ArgumentException) { }
            Console.WriteLine("PASS authentication, binary save/load and isolation");

            var pending = new SaveWrite(0, 1, original);
            Check((await a.StoreAsync(pending, key, access)).Revision == 2, "update");
            var old = new SaveWrite(0, 0, first.CopyData(), uint.MaxValue, first.RequestId);
            var duplicate = await a.StoreAsync(old, key, access);
            Check(duplicate.Status == SaveStatus.Success && duplicate.Revision == 1, "old receipt replay");
            var stale = await a.StoreAsync(new SaveWrite(0, 1, original), key, access);
            Check(stale.Status == SaveStatus.Conflict && stale.Revision == 2 && !stale.Retryable, "conflict");
            var reused = new SaveWrite(0, 0, original, uint.MaxValue, first.RequestId);
            Check((await a.StoreAsync(reused, key, access)).Status == SaveStatus.Conflict, "mismatched request");
            loaded = await a.LoadAsync(0, key, access);
            Check(loaded.Revision == 2 && loaded.Data.SequenceEqual(original), "no late overwrite");
            Console.WriteLine("PASS conflict and idempotent replay after later update");

            Check((await probe.LoadAsync(0, key, access)).Status == SaveStatus.RedirectRejected, "redirect");
            Check((await probe.LoadAsync(1, key, access)).Status == SaveStatus.InvalidResponse, "invalid success");
            Check((await probe.LoadAsync(2, key, access)).Status == SaveStatus.InvalidResponse, "proxy 404");
            var busy = await probe.LoadAsync(3, key, access);
            Check(busy.Status == SaveStatus.Busy && busy.Retryable, "finite busy retries");
            var lost = new SaveWrite(7, 0, original);
            var replay = await probe.StoreAsync(lost, key, access);
            Check(replay.Status == SaveStatus.Success && replay.Revision == 1, "lost receipt recovery");
            Check((await a.LoadAsync(7, key, access)).Data.SequenceEqual(original), "recovered data");
            try
            {
                await a.LoadAsync(0, key, access, new CancellationToken(true));
                Check(false, "cancelled request");
            }
            catch (OperationCanceledException) { }
            Console.WriteLine("PASS redirect refusal, malformed responses, bounded retries, lost ACK and cancellation");

            var max = new byte[SaveClient.MaxBytes];
            max[0] = 128;
            max[max.Length - 1] = 255;
            await Task.Delay(600);
            Check((await b.StoreAsync(new SaveWrite(7, 0, max), second, access)).Status == SaveStatus.Success,
                "max upload");
            Check((await b.LoadAsync(7, second, access)).Data.SequenceEqual(max), "max download");
            Console.WriteLine("PASS 256 KiB boundary");
        }
    }
}

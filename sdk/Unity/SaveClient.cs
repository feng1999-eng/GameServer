// Native .NET / Unity Mono. No UnityEngine, persistent storage, or game dependencies.
using System;
using System.Globalization;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace GameServer
{
    public enum SaveStatus
    {
        Success, NotFound, Conflict, Unauthorized, BadRequest, TooLarge, Capacity,
        Busy, StorageUnavailable, TransportError, Timeout, RedirectRejected,
        InvalidResponse, UnexpectedStatus
    }

    public sealed class SaveResult
    {
        public SaveStatus Status { get; }
        public int HttpStatus { get; }
        // Current server revision on conflict, acknowledged revision on success.
        public long Revision { get; }
        public uint FormatVersion { get; }
        public byte[] Data { get; }
        public bool Retryable => Status == SaveStatus.Busy || Status == SaveStatus.Timeout ||
            Status == SaveStatus.TransportError || Status == SaveStatus.StorageUnavailable;

        internal SaveResult(SaveStatus status, int httpStatus = 0, long revision = 0,
            uint formatVersion = 0, byte[] data = null)
        {
            Status = status;
            HttpStatus = httpStatus;
            Revision = revision;
            FormatVersion = formatVersion;
            Data = data;
        }
    }

    // The request ID and payload must stay together even after a lost acknowledgement.
    public sealed class SaveWrite
    {
        public int Slot { get; }
        public long ExpectedRevision { get; }
        public uint FormatVersion { get; }
        public string RequestId { get; }
        private readonly byte[] _data;

        public SaveWrite(int slot, long expectedRevision, byte[] data,
            uint formatVersion = 1, string requestId = null)
        {
            SaveClient.CheckSlot(slot);
            if (expectedRevision < 0 || expectedRevision == long.MaxValue)
                throw new ArgumentOutOfRangeException(nameof(expectedRevision));
            if (formatVersion == 0) throw new ArgumentOutOfRangeException(nameof(formatVersion));
            if (data == null || data.Length < 1 || data.Length > SaveClient.MaxBytes)
                throw new ArgumentOutOfRangeException(nameof(data));
            if (requestId != null && !SaveClient.IsHex(requestId, 32))
                throw new ArgumentException("Expected 32 lowercase hex characters.", nameof(requestId));
            Slot = slot;
            ExpectedRevision = expectedRevision;
            FormatVersion = formatVersion;
            RequestId = requestId ?? SaveClient.RandomHex(16);
            _data = (byte[])data.Clone();
        }

        public byte[] CopyData() => (byte[])_data.Clone();

        internal void Attach(HttpRequestMessage request)
        {
            request.Content = new ByteArrayContent(_data);
            request.Content.Headers.ContentType = new MediaTypeHeaderValue("application/octet-stream");
            request.Headers.Add("X-Request-ID", RequestId);
            request.Headers.Add("X-Expected-Revision", ExpectedRevision.ToString(CultureInfo.InvariantCulture));
            request.Headers.Add("X-Format-Version", FormatVersion.ToString(CultureInfo.InvariantCulture));
        }
    }

    /// Reuse per origin and game. Credentials are scoped to individual calls.
    public sealed class SaveClient : IDisposable
    {
        public const int MaxBytes = 256 * 1024;
        private readonly Uri _baseUri;
        private readonly HttpClient _client;
        private readonly int _maxRetries;

        public SaveClient(string origin, string game, int maxRetries = 2)
        {
            if (string.IsNullOrEmpty(game) || game.Length > 32)
                throw new ArgumentException("Invalid game ID.", nameof(game));
            foreach (char c in game)
                if (!(c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '-'))
                    throw new ArgumentException("Invalid game ID.", nameof(game));
            if (maxRetries < 0 || maxRetries > 3) throw new ArgumentOutOfRangeException(nameof(maxRetries));
            _baseUri = new Uri(CheckOrigin(origin), "/v1/saves/" + game + "/");
            _maxRetries = maxRetries;
            var handler = new HttpClientHandler
            {
                AllowAutoRedirect = false,
                UseCookies = false,
                UseProxy = false
            };
            _client = new HttpClient(handler)
            {
                Timeout = TimeSpan.FromSeconds(30),
                MaxResponseContentBufferSize = MaxBytes
            };
        }

        private static Uri CheckOrigin(string value)
        {
            Uri uri;
            if (string.IsNullOrEmpty(value) || !Uri.TryCreate(value, UriKind.Absolute, out uri) ||
                (uri.Scheme != Uri.UriSchemeHttps && uri.Scheme != Uri.UriSchemeHttp) ||
                !uri.IsWellFormedOriginalString() || string.IsNullOrEmpty(uri.Host) ||
                uri.Port < 1 || uri.UserInfo.Length != 0)
                throw new ArgumentException("Expected an HTTP(S) origin.", nameof(value));

            // Compare the original string with the parsed authority. Reject even a path
            // that Uri would normalize to "/", query delimiters, or disguised hosts.
            string input = value.EndsWith("/", StringComparison.Ordinal)
                ? value.Substring(0, value.Length - 1) : value;
            string authority = uri.Scheme + "://" + uri.Authority;
            if (!string.Equals(input, authority, StringComparison.OrdinalIgnoreCase) &&
                !(uri.IsDefaultPort && string.Equals(input, authority + ":" +
                    uri.Port.ToString(CultureInfo.InvariantCulture), StringComparison.OrdinalIgnoreCase)))
                throw new ArgumentException("Expected an origin without path or credentials.", nameof(value));

            // Permit plain HTTP only for literal loopback development addresses.
            if (uri.Scheme != Uri.UriSchemeHttps && !(uri.Scheme == Uri.UriSchemeHttp &&
                (uri.Host == "127.0.0.1" || uri.Host == "[::1]")))
                throw new ArgumentException("HTTPS required outside loopback.", nameof(value));
            return uri;
        }

        internal static void CheckSlot(int slot)
        {
            if (slot < 0 || slot > 7) throw new ArgumentOutOfRangeException(nameof(slot));
        }

        internal static bool IsHex(string text, int length)
        {
            if (text == null || text.Length != length) return false;
            foreach (char c in text)
                if (!(c >= '0' && c <= '9' || c >= 'a' && c <= 'f')) return false;
            return true;
        }

        public static string NewSaveKey() => RandomHex(32);

        internal static string RandomHex(int count)
        {
            var bytes = new byte[count];
            using (var rng = RandomNumberGenerator.Create()) rng.GetBytes(bytes);
            const string hex = "0123456789abcdef";
            var chars = new char[count * 2];
            for (int i = 0; i < count; i++)
            {
                chars[i * 2] = hex[bytes[i] >> 4];
                chars[i * 2 + 1] = hex[bytes[i] & 15];
            }
            return new string(chars);
        }

        public Task<SaveResult> LoadAsync(int slot, string saveKey, string access = null,
            CancellationToken cancellationToken = default(CancellationToken))
        {
            CheckSlot(slot);
            return SendAsync(slot, null, saveKey, access, cancellationToken);
        }

        public Task<SaveResult> StoreAsync(SaveWrite write, string saveKey, string access = null,
            CancellationToken cancellationToken = default(CancellationToken))
        {
            if (write == null) throw new ArgumentNullException(nameof(write));
            return SendAsync(write.Slot, write, saveKey, access, cancellationToken);
        }

        private async Task<SaveResult> SendAsync(int slot, SaveWrite write, string key, string access,
            CancellationToken cancellationToken)
        {
            if (!IsHex(key, 64)) throw new ArgumentException("Expected a 64-character lowercase save key.");
            if (!string.IsNullOrEmpty(access))
            {
                if (access.Length < 32 || access.Length > 96)
                    throw new ArgumentException("Invalid deployment access token.");
                foreach (char c in access)
                    if (c < '!' || c > '~') throw new ArgumentException("Invalid deployment access token.");
            }

            var uri = new Uri(_baseUri, slot.ToString(CultureInfo.InvariantCulture));
            for (int attempt = 0; ; attempt++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                SaveResult result;
                try
                {
                    using (var request = new HttpRequestMessage(write == null ? HttpMethod.Get : HttpMethod.Put, uri))
                    {
                        request.Headers.Add("X-Save-Key", key);
                        if (!string.IsNullOrEmpty(access))
                            request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", access);
                        write?.Attach(request);
                        using (var response = await _client.SendAsync(request, cancellationToken).ConfigureAwait(false))
                            result = await DecodeAsync(response, write).ConfigureAwait(false);
                    }
                }
                catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
                {
                    result = new SaveResult(SaveStatus.Timeout);
                }
                catch (HttpRequestException)
                {
                    result = new SaveResult(SaveStatus.TransportError);
                }
                cancellationToken.ThrowIfCancellationRequested();
                if (!result.Retryable || attempt >= _maxRetries) return result;
                await Task.Delay(500 << attempt, cancellationToken).ConfigureAwait(false);
            }
        }

        private static bool Number(HttpResponseMessage response, string name, out long value)
        {
            value = 0;
            System.Collections.Generic.IEnumerable<string> values;
            if (!response.Headers.TryGetValues(name, out values)) return false;
            using (var fields = values.GetEnumerator())
                return fields.MoveNext() && long.TryParse(fields.Current, NumberStyles.None,
                    CultureInfo.InvariantCulture, out value) && !fields.MoveNext();
        }

        private static async Task<SaveResult> DecodeAsync(HttpResponseMessage response, SaveWrite write)
        {
            int code = (int)response.StatusCode;
            long revision, format;
            switch (code)
            {
                case 200:
                    if (!Number(response, "X-Revision", out revision) || revision < 1 ||
                        !Number(response, "X-Format-Version", out format) || format < 1 || format > uint.MaxValue)
                        return new SaveResult(SaveStatus.InvalidResponse, code);
                    var data = await response.Content.ReadAsByteArrayAsync().ConfigureAwait(false);
                    if (write != null)
                    {
                        if (data.Length != 0 || revision != write.ExpectedRevision + 1 || format != write.FormatVersion)
                            return new SaveResult(SaveStatus.InvalidResponse, code);
                        return new SaveResult(SaveStatus.Success, code, revision, (uint)format);
                    }
                    if (data.Length < 1 || data.Length > MaxBytes)
                        return new SaveResult(SaveStatus.InvalidResponse, code);
                    return new SaveResult(SaveStatus.Success, code, revision, (uint)format, data);
                case 400: return new SaveResult(SaveStatus.BadRequest, code);
                case 401: return new SaveResult(SaveStatus.Unauthorized, code);
                case 404:
                    // A generic reverse-proxy 404 does not mean an empty save slot.
                    var missing = await response.Content.ReadAsByteArrayAsync().ConfigureAwait(false);
                    return new SaveResult(missing.Length == 9 && Encoding.ASCII.GetString(missing) == "NOT_FOUND"
                        ? SaveStatus.NotFound : SaveStatus.InvalidResponse, code);
                case 409:
                    return Number(response, "X-Revision", out revision)
                        ? new SaveResult(SaveStatus.Conflict, code, revision)
                        : new SaveResult(SaveStatus.InvalidResponse, code);
                case 413: return new SaveResult(SaveStatus.TooLarge, code);
                case 429: return new SaveResult(SaveStatus.Busy, code);
                case 408: case 504: return new SaveResult(SaveStatus.Timeout, code);
                case 502: case 503: return new SaveResult(SaveStatus.StorageUnavailable, code);
                case 507: return new SaveResult(SaveStatus.Capacity, code);
                default:
                    return new SaveResult(code >= 300 && code < 400
                        ? SaveStatus.RedirectRejected : SaveStatus.UnexpectedStatus, code);
            }
        }

        public void Dispose() => _client.Dispose();
    }
}

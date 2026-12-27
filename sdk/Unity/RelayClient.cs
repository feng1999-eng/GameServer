using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net.WebSockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace NinjaReel.App
{
    /// One room per instance. Call Connect, Pump, Send and Dispose on the game thread.
    public sealed class RelayClient : IDisposable
    {
        public event Action<byte, byte, byte[]> Packet;
        public event Action Changed;
        public string Code { get; private set; } = "";
        public int Seat { get; private set; } = -1;
        public int Mask { get; private set; }
        public int ReservedMask { get; private set; } = -1;
        public bool Connected { get; private set; }
        public string Status { get; private set; } = "离线";
        private readonly CancellationTokenSource _stop = new CancellationTokenSource();
        private readonly ConcurrentQueue<Action> _dispatch = new ConcurrentQueue<Action>();
        private Link _link;
        private uint _epoch, _seq;
        private bool _started;
        private int _overflow;
        private readonly string _game;
        public RelayClient(string game = "ninjareel") { _game = game; }

        [Serializable] private sealed class Settings { public string url = ""; public string access = ""; }
        public void Connect(string url, string access, string code)
        {
            if (_started) throw new InvalidOperationException("Create a new client to switch rooms.");
            _started = true;
            if (string.IsNullOrWhiteSpace(url))
            {
                string file = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Personal),
                                            "Library", "Application Support", "GameServer", "client.json");
                if (File.Exists(file))
                {
                    var options = UnityEngine.JsonUtility.FromJson<Settings>(File.ReadAllText(file));
                    url = options.url;
                    access = options.access;
                }
                else url = "ws://127.0.0.1:17890/ws";
            }
            var uri = new Uri(url);
            if (uri.Scheme != "wss" && !(uri.IsLoopback && uri.Scheme == "ws"))
                throw new ArgumentException("WSS required");
            Code = (code ?? "").Trim();
            Status = "连接中";
            string room = Code;
            _ = Task.Run(() => Run(uri, access ?? "", room, _stop.Token));
        }

        public void Pump()
        {
            if (Interlocked.Exchange(ref _overflow, 0) != 0)
            {
                while (_dispatch.TryDequeue(out _)) { }
                _link = null;
                Connected = false;
                Mask = 0;
                Status = "游戏挂起过久，请退出重连";
                Changed?.Invoke();
                return;
            }
            for (int i=0; i<12 && !_stop.IsCancellationRequested && _dispatch.TryDequeue(out var cb); ++i)
                cb();
        }
        public void Send(byte kind, byte to, byte[] payload)
        {
            if (!Connected) return;
            if (payload == null || payload.Length == 0 || payload.Length > 16372)
                throw new ArgumentException("Payload must contain 1..16372 bytes");
            var f = new byte[payload.Length+12];
            f[0] = kind; f[1] = (byte)Seat; f[2] = to;
            Put(f,4,_epoch); Put(f,8,++_seq);
            Buffer.BlockCopy(payload,0,f,12,payload.Length);
            _link?.Enqueue(f);
        }
        private static void Put(byte[] f, int off, uint v)
        {
            for(int i=0;i<4;i++) f[off+i]=(byte)(v>>(8*i));
        }
        private sealed class Link
        {
            public readonly ClientWebSocket Ws = new ClientWebSocket();
            public readonly ConcurrentQueue<byte[]> Queue = new ConcurrentQueue<byte[]>();
            public readonly SemaphoreSlim Signal = new SemaphoreSlim(0);
            public void Enqueue(byte[] packet)
            {
                if(Queue.Count>=64) { Ws.Abort(); return; }
                Queue.Enqueue(packet);
                Signal.Release();
            }
            public async Task Write(CancellationToken token)
            {
                try
                {
                    while(true)
                    {
                        await Signal.WaitAsync(token);
                        if(!Queue.TryDequeue(out var packet)) continue;
                        await Ws.SendAsync(new ArraySegment<byte>(packet),WebSocketMessageType.Binary,true,token);
                        if(packet[0]==126) { Ws.Abort(); break; }
                    }
                }
                catch(Exception) { Ws.Abort(); }
            }
        }
        private void Post(Link link, Action cb)
        {
            if(_dispatch.Count>=512)
            {
                Interlocked.Exchange(ref _overflow, 1);
                _stop.Cancel();
                link.Ws.Abort();
                throw new IOException();
            }
            _dispatch.Enqueue(cb);
        }
        private async Task Run(Uri uri,string access,string code,CancellationToken token)
        {
            var resume="";
            DateTime until=DateTime.UtcNow.AddSeconds(15);
            while(!token.IsCancellationRequested)
            {
                var link=new Link();
                string failure=null;
                using(var life=CancellationTokenSource.CreateLinkedTokenSource(token))
                using(var ws=link.Ws)
                {
                    Task sending=null;
                    try
                    {
                        life.CancelAfter(10000);
                        ws.Options.KeepAliveInterval=TimeSpan.FromSeconds(5);
                        await ws.ConnectAsync(uri,life.Token);
                        sending=link.Write(life.Token);
                        link.Enqueue(Hello(_game,access,code,resume));
                        var buf=new byte[16384];
                        while(!token.IsCancellationRequested)
                        {
                            int len=0;
                            WebSocketReceiveResult rr;
                            do
                            {
                                if(len>=buf.Length) throw new IOException();
                                rr=await ws.ReceiveAsync(new ArraySegment<byte>(buf,len,buf.Length-len),life.Token);
                                if(rr.MessageType!=WebSocketMessageType.Binary) throw new IOException();
                                len+=rr.Count;
                            } while(!rr.EndOfMessage);
                            if(len<1) throw new IOException();
                            if(resume.Length!=0) life.CancelAfter(25000);
                            if(len==1 && buf[0]==125) continue;
                            if(buf[0]==127) { failure=Encoding.UTF8.GetString(buf,1,len-1); break; }
                            if(buf[0]==0)
                            {
                                var w=new Welcome(buf,len);
                                code=w.Code; resume=w.Resume;
                                life.CancelAfter(25000);
                                until=DateTime.MaxValue;
                                Post(link,()=>{
                                    _link=link; Seat=w.Seat; Code=w.Code; _epoch=w.Epoch; Mask=w.Mask; ReservedMask=w.Reserved;
                                    Connected=true; Status="已连接"; Changed?.Invoke();
                                });
                            }
                            else if(len>12)
                            {
                                byte kind=buf[0],from=buf[1];
                                var body=new byte[len-12];
                                Buffer.BlockCopy(buf,12,body,0,body.Length);
                                Post(link,()=>Packet?.Invoke(kind,from,body));
                            }
                        }
                    }
                    catch(Exception) { }
                    finally
                    {
                        life.Cancel();
                        if(sending!=null) await sending;
                    }
                }
                if(token.IsCancellationRequested) return;
                if(until==DateTime.MaxValue) until=DateTime.UtcNow.AddSeconds(55);
                bool retry=(failure==null || failure=="BUSY") && DateTime.UtcNow<until;
                if(_dispatch.Count>=512) { Interlocked.Exchange(ref _overflow, 1); return; }
                _dispatch.Enqueue(()=>{_link=null;Connected=false;Mask=0;Status=failure??(retry?"重连中":"连接超时"); Changed?.Invoke();});
                if(!retry)return;
                await Task.Delay(1200,token);
            }
        }
        public void Dispose()
        {
            if(_stop.IsCancellationRequested) return;
            if(Connected) { _link?.Enqueue(new byte[]{126}); _stop.CancelAfter(350); }
            else _stop.Cancel();
            Connected=false; Changed=null; Packet=null;
        }
        // Small proto3 subset. Field numbers are defined by protocols/v1.md.
        private static byte[] Hello(string game,string access,string code,string resume)
        {
            using(var b=new MemoryStream())
            {
                b.WriteByte(0); Field(b,10,game); b.WriteByte(16); b.WriteByte(1);
                Field(b,26,code); Field(b,34,resume); Field(b,42,access);
                return b.ToArray();
            }
        }
        private static void Field(Stream b,byte key,string value)
        {
            if(value.Length==0)return;
            var bytes=Encoding.UTF8.GetBytes(value);
            if(bytes.Length>127) throw new ArgumentException("Field too long");
            b.WriteByte(key); b.WriteByte((byte)bytes.Length); b.Write(bytes,0,bytes.Length);
        }
        private sealed class Welcome
        {
            public string Code="",Resume="";
            public int Seat,Mask,Reserved=-1;
            public uint Epoch;
            public Welcome(byte[] b,int n)
            {
                int p=1;
                while(p<n)
                {
                    uint tag=Read(b,n,ref p);
                    if((tag&7)==2)
                    {
                        int size=checked((int)Read(b,n,ref p));
                        if(size>n-p) throw new IOException();
                        if(tag==10) Code=Encoding.UTF8.GetString(b,p,size);
                        if(tag==34) Resume=Encoding.UTF8.GetString(b,p,size);
                        p+=size;
                    }
                    else if((tag&7)==0)
                    {
                        uint v=Read(b,n,ref p);
                        if(tag==16)Seat=(int)v;
                        if(tag==24)Epoch=v;
                        if(tag==40)Mask=(int)v;
                        if(tag==48)Reserved=(int)v;
                    }
                    else throw new IOException();
                }
                if(Code.Length!=6 || Resume.Length==0 || Seat<0 || Seat>3)throw new IOException();
            }
            private static uint Read(byte[] b,int n,ref int p)
            {
                uint v=0;
                for(int i=0;i<35 && p<n;i+=7)
                {
                    byte t=b[p++];v|=(uint)(t&127)<<i;
                    if(t<128)return v;
                }
                throw new IOException();
            }
        }
    }
}

using System;
using System.Threading;
using NinjaReel.App;

static class UnitySmoke
{
    static void Main()
    {
        string url = Environment.GetEnvironmentVariable("GS_URL") ?? "ws://127.0.0.1:17890/ws";
        string access = Environment.GetEnvironmentVariable("GS_ACCESS") ?? "";
        using(var a = new RelayClient())
        using(var b = new RelayClient())
        {
            int rx=0;
            a.Packet += (kind,from,data)=>{ if(kind==1 && from==1) a.Send(2,255,data); };
            b.Packet += (kind,from,data)=>{if(kind==2 && from==0 && data.Length==2 && data[0]==(byte)rx && data[1]==88) rx++;};
            a.Connect(url,access,"");
            Wait(a,b,()=>a.Connected);
            b.Connect(url,access,a.Code);
            Wait(a,b,()=>b.Seat==1 && a.Seat==0 && a.Mask==3 && b.Mask==3);
            for(int i=0;i<50;i++)
            {
                b.Send(1,0,new byte[]{(byte)i,88});
                Wait(a,b,()=>rx==i+1);
                Thread.Sleep(20);
            }
            Console.WriteLine("Two C# clients, input and state round trips: "+rx);
        }
        Thread.Sleep(400);
    }
    static void Wait(RelayClient a,RelayClient b,Func<bool> predicate)
    {
        var t=DateTime.UtcNow.AddSeconds(19);
        while(!predicate()){
            a.Pump(); b.Pump();
            if(DateTime.UtcNow>t)throw new Exception("timeout: "+a.Status+"/"+b.Status);
            Thread.Sleep(3);
        }
    }
}

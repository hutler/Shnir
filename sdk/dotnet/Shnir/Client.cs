using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Text;
using System.Text.Json;

namespace Shnir;
public sealed class Client : SafeHandle
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly struct Text(IntPtr data, nuint count)
    {
        public readonly IntPtr Pointer = data;
        public readonly nuint Length = count;
    }
    private sealed class Buffer : IDisposable
    {
        public Text Value { get; }
        public Buffer(string s)
        {
            var n = Encoding.UTF8.GetByteCount(s);
            if (n > 16384) throw new ArgumentOutOfRangeException(nameof(s));
            Value = new Text(Marshal.StringToCoTaskMemUTF8(s), (nuint)n);
        }
        public void Dispose() => Marshal.FreeCoTaskMem(Value.Pointer);
    }
    [DllImport("shnir_sdk", CallingConvention=CallingConvention.Cdecl)]
    private static extern uint shnir_abi();
    [DllImport("shnir_sdk", CallingConvention=CallingConvention.Cdecl)]
    private static extern IntPtr shnir_init(Text root, Text project, Text build, uint consent);
    [DllImport("shnir_sdk", CallingConvention=CallingConvention.Cdecl)]
    private static extern int shnir_call(Client sdk, uint op, Text a, Text b, uint ms);
    [DllImport("shnir_sdk", CallingConvention=CallingConvention.Cdecl)]
    private static extern void shnir_shutdown(IntPtr client);
    public override bool IsInvalid => handle == IntPtr.Zero;
    protected override bool ReleaseHandle() { shnir_shutdown(handle); return true; }
    public Client(string root, string project, string build, bool consent) : base(IntPtr.Zero, true)
    {
        if (shnir_abi()!=1) throw new NotSupportedException("Shnir ABI");
        using var r=new Buffer(root);
        using var p=new Buffer(project);
        using var b=new Buffer(build);
        SetHandle(shnir_init(r.Value,p.Value,b.Value,consent?1u:0u));
        if (IsInvalid && consent) throw new IOException("Shnir init failed");
    }
    private bool Call(uint op,string a="",string b="",uint timeout=0)
    {
        if (IsInvalid || IsClosed) return false;
        using var x=new Buffer(a);
        using var y=new Buffer(b);
        return shnir_call(this,op,x.Value,y.Value,timeout)==0;
    }
    public bool Tag(string key,string value)=>Call(1,key,value);
    public bool GameField(string key,string value)=>Call(11,key,value);
    public bool Breadcrumb(string category,string action)=>Call(2,category,action);
    public bool Capture(string type,string message)=>Call(3,type,message);
    public bool Flush(uint ms)=>Call(4,timeout:ms);
    public bool StartSession(string channel)=>Call(7,channel);
    public bool StartSession(string channel, Guid sessionId)=>Call(10,channel,sessionId.ToString("N"));
    public bool EndSession()=>Call(8);
    public bool StartMonitor(string origin)=>Call(12,origin);
    public bool FrameUs(uint us)=>!IsInvalid && !IsClosed && shnir_call(this,13,default,default,us)==0;
    public bool MemoryMiB(uint? ram,uint? vram)=>Call(14,ram?.ToString(System.Globalization.CultureInfo.InvariantCulture)??"",vram?.ToString(System.Globalization.CultureInfo.InvariantCulture)??"");
    public bool PauseMonitor(bool paused)=>Call(15,timeout:paused?1u:0u);
    public bool StopMonitor()=>Call(16);
    public bool Crash(string type,string message)=>Call(9,type,message);
    public bool Revoke()=>Call(5);
    public bool Capture(Exception e)
    {
        // Keep method names and exception types. Never serialize exception.Data or source paths.
        var frames=new List<string>();
        var types=new List<string>();
        for(Exception? cause=e; cause!=null && types.Count<8; cause=cause.InnerException)
        {
            types.Add(cause.GetType().Name);
            foreach(var frame in new StackTrace(cause,false).GetFrames().Take(4))
            {
                var method=frame.GetMethod();
                var name=$"{method?.DeclaringType?.Name}.{method?.Name}";
                if(Encoding.UTF8.GetByteCount(name)<=220) frames.Add(name);
            }
        }
        return Call(6,types[0],JsonSerializer.Serialize(new {message=string.Join(" -> ",types),frames}));
    }
}

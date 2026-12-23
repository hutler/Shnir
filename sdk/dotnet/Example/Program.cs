using var sdk=new Shnir.Client(args[0],args[1],"sample-06",true);
if(sdk.Flush(0) || !sdk.Tag("language","dotnet") || !sdk.Breadcrumb("scene","start")) return 1;
if(!sdk.GameField("map","map-003") || !sdk.GameField("rhi","null") || !sdk.GameField("gpu","unknown")) return 1;
if(args[2] is "clean" or "interrupted" or "crash"){
    if(!sdk.StartSession("qa",Guid.NewGuid())) return 5;
    if(args[2]=="clean"){
        if(!sdk.StartMonitor("heartbeat") || !sdk.FrameUs(16667) || !sdk.MemoryMiB(512,null) ||
           !sdk.PauseMonitor(true) || !sdk.PauseMonitor(false))return 11;
        return sdk.EndSession() && !sdk.FrameUs(1)?0:6;
    }
    if(args[2]=="crash") return sdk.Crash("SessionFault","offline")?0:7;
    return 0;
}
if(args[2]=="deny") return sdk.Revoke() && !sdk.Capture("Ignored","disabled") ? 0:2;
for(int i=0;i<10;i++)
{
    try
    {
        try { throw new ArgumentException("private-probe"); }
        catch(Exception inner) { throw new InvalidOperationException("private-probe",inner); }
    }
    catch(Exception e) { if(!sdk.Capture(e)) return 3; }
}
return sdk.Flush(1000)?0:4;

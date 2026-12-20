using var sdk=new Shnir.Client(args[0],args[1],"sample-06",true);
if(sdk.Flush(0) || !sdk.Tag("language","dotnet") || !sdk.Breadcrumb("scene","start")) return 1;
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

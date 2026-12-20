using UnrealBuildTool;
public class ProbeTarget : TargetRules {
 public ProbeTarget(TargetInfo Target):base(Target){
 Type=TargetType.Game; DefaultBuildSettings=BuildSettingsVersion.Latest;
 IncludeOrderVersion=EngineIncludeOrderVersion.Latest; ExtraModuleNames.Add("Probe");
 }
}
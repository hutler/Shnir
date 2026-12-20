using UnrealBuildTool;
public class ProbeEditorTarget : TargetRules {
 public ProbeEditorTarget(TargetInfo Target):base(Target){
 Type=TargetType.Editor; DefaultBuildSettings=BuildSettingsVersion.Latest;
 IncludeOrderVersion=EngineIncludeOrderVersion.Latest; ExtraModuleNames.Add("Probe");
 }
}
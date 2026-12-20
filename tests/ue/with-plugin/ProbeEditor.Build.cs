using UnrealBuildTool;
public class ProbeEditor : ModuleRules {
 public ProbeEditor(ReadOnlyTargetRules Target):base(Target) {
  PCHUsage=PCHUsageMode.UseExplicitOrSharedPCHs;
  PrivateDependencyModuleNames.AddRange(new[]{"Core","CoreUObject","Engine","ShnirUE","UnrealEd","BlueprintGraph","Kismet","KismetCompiler"});
 }
}

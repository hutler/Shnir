using UnrealBuildTool;
using System.IO;
public class ShnirUE : ModuleRules {
 public ShnirUE(ReadOnlyTargetRules Target):base(Target) {
  PCHUsage=PCHUsageMode.UseExplicitOrSharedPCHs;
  PublicDependencyModuleNames.AddRange(new[]{"Core","CoreUObject","Engine"});
  string sdk=Path.Combine(PluginDirectory,"ThirdParty");
  PrivateIncludePaths.Add(sdk);
  PublicAdditionalLibraries.Add(Path.Combine(sdk,"shnir_sdk.dll.lib"));
  RuntimeDependencies.Add("$(BinaryOutputDir)/shnir_sdk.dll",Path.Combine(sdk,"shnir_sdk.dll"));
 }
}

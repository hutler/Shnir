#include "CoreMinimal.h"
#include "Modules/ModuleManager.h"
#include "GenericPlatform/GenericPlatformCrashContext.h"
#include <intrin.h>
class FProbe : public FDefaultGameModuleImpl {
public:
 void StartupModule() override {
 FCoreDelegates::OnFEngineLoopInitComplete.AddLambda([] {
 FGenericCrashContext::SetGameData(TEXT("ShnirBuildId"),TEXT("probe-584"));
 FGenericCrashContext::SetGameData(TEXT("ShnirMap"),TEXT("Entry"));
 if(FParse::Param(FCommandLine::Get(),TEXT("TestEnsure"))) { ensureAlwaysMsgf(false,TEXT("Test ensure")); }
 if(FParse::Param(FCommandLine::Get(),TEXT("TestCrash"))) { __ud2(); }
 if(FParse::Param(FCommandLine::Get(),TEXT("TestAssert"))) { UE_LOG(LogTemp,Fatal,TEXT("Test crash")); }
 FPlatformMisc::RequestExit(false);
 });
 }
};
IMPLEMENT_PRIMARY_GAME_MODULE(FProbe, Probe, "Probe");

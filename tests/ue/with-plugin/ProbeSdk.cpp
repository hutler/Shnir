#include "CoreMinimal.h"
#include "Engine/World.h"
#include "GameFramework/Actor.h"
#include "ShnirLibrary.h"
namespace {
struct FMapProbe {
 FMapProbe() {
  FCoreUObjectDelegates::PostLoadMapWithWorld.AddLambda([](UWorld* World) {
    if(!World || !World->IsGameWorld() || !FParse::Param(FCommandLine::Get(),TEXT("TestSdk")))return;
    const bool Consent=!FParse::Param(FCommandLine::Get(),TEXT("NoConsent"));
    for(int Pass=0;Pass<2;++Pass)
      UShnirLibrary::InitializeShnirSession(TEXT("probe"),TEXT("probe-584"),Consent,TEXT("qa"));
    UShnirLibrary::ShnirContext(TEXT("Entry"));
    UShnirLibrary::ShnirTag(TEXT("scene"),TEXT("qa"));
    UShnirLibrary::ShnirBreadcrumb(TEXT("scene"),TEXT("begin"));
    UShnirLibrary::ShnirCapture(TEXT("NativeError"),TEXT("handled"));
    UClass* Type=LoadClass<AActor>(nullptr,TEXT("/Game/BP_Shnir.BP_Shnir_C"));
    if(Type)World->SpawnActor<AActor>(Type,FVector::ZeroVector,FRotator::ZeroRotator);
    FTSTicker::GetCoreTicker().AddTicker(FTickerDelegate::CreateLambda([](float){
      UShnirLibrary::ShutdownShnir(false);FPlatformMisc::RequestExit(false);return false;
    }),1.0f);
  });
 }
};
// Register after CoreUObject init, before the first map.
}
void RegisterProbeSdk(){static FMapProbe MapProbe;}

void StartProbeSession(){UShnirLibrary::InitializeShnirSession(TEXT("probe"),TEXT("probe-584"),true,TEXT("qa"));}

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
    UShnirLibrary::ShnirGameField(TEXT("rhi"),TEXT("null"));
    UShnirLibrary::ShnirGameField(TEXT("gpu"),TEXT("unknown"));
    UShnirLibrary::ShnirGameField(TEXT("ram"),TEXT("16-31"));
    UShnirLibrary::ShnirGameField(TEXT("ram"),TEXT(""));
    UShnirLibrary::ShnirGameField(TEXT("driver"),TEXT("serial-1234567"));
    UShnirLibrary::ShnirGameField(TEXT("content"),TEXT("v042"));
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

void StartProbeSession(){
 UShnirLibrary::InitializeShnirSession(TEXT("probe"),TEXT("probe-584"),true,TEXT("qa"));
 UShnirLibrary::ShnirGameField(TEXT("rhi"),TEXT("null"));
 UShnirLibrary::ShnirGameField(TEXT("gpu"),TEXT("unknown"));
 UShnirLibrary::ShnirGameField(TEXT("driver"),TEXT("serial-1234567"));
}

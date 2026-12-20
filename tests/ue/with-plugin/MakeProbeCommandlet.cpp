#include "MakeProbeCommandlet.h"
#include "ShnirLibrary.h"
#include "GameFramework/Actor.h"
#include "Engine/Blueprint.h"
#include "Engine/BlueprintGeneratedClass.h"
#include "Kismet2/KismetEditorUtilities.h"
#include "Kismet2/BlueprintEditorUtils.h"
#include "K2Node_Event.h"
#include "K2Node_CallFunction.h"
#include "EdGraphSchema_K2.h"
#include "UObject/SavePackage.h"
#include "Misc/PackageName.h"
IMPLEMENT_MODULE(FDefaultModuleImpl,ProbeEditor)
UMakeProbeCommandlet::UMakeProbeCommandlet(){IsEditor=true;LogToConsole=true;}
int32 UMakeProbeCommandlet::Main(const FString&) {
 const FString Path=TEXT("/Game/BP_Shnir");
 UPackage* Pkg=CreatePackage(*Path);
 UBlueprint* BP=FKismetEditorUtilities::CreateBlueprint(AActor::StaticClass(),Pkg,FName(TEXT("BP_Shnir")),BPTYPE_Normal,UBlueprint::StaticClass(),UBlueprintGeneratedClass::StaticClass());
 if(!BP || BP->UbergraphPages.Num()==0)return 1;
 UEdGraph* G=BP->UbergraphPages[0];
 UK2Node_Event* Start=nullptr;
 for(UEdGraphNode* Node:G->Nodes){
  UK2Node_Event* E=Cast<UK2Node_Event>(Node);
  if(E && E->EventReference.GetMemberName()==FName(TEXT("ReceiveBeginPlay")))Start=E;
 }
 if(!Start){
  FGraphNodeCreator<UK2Node_Event> Event(*G);
  Start=Event.CreateNode();
  Start->EventReference.SetExternalMember(FName(TEXT("ReceiveBeginPlay")),AActor::StaticClass());
  Start->bOverrideFunction=true;
  Event.Finalize();
 }
 Start->SetEnabledState(ENodeEnabledState::Enabled);
 FGraphNodeCreator<UK2Node_CallFunction> Create(*G);
 auto* Call=Create.CreateNode();
 Call->SetFromFunction(UShnirLibrary::StaticClass()->FindFunctionByName(TEXT("ShnirCapture")));
 Create.Finalize();
 Call->FindPinChecked(TEXT("ErrorType"))->DefaultValue=TEXT("BlueprintError");
 Call->FindPinChecked(TEXT("Message"))->DefaultValue=TEXT("handled");
 Start->FindPinChecked(UEdGraphSchema_K2::PN_Then)->MakeLinkTo(Call->GetExecPin());
 FBlueprintEditorUtils::MarkBlueprintAsStructurallyModified(BP);
 FKismetEditorUtilities::CompileBlueprint(BP);
 if(BP->Status==BS_Error)return 2;
 FSavePackageArgs Save;Save.TopLevelFlags=RF_Public|RF_Standalone;
 const FString File=FPackageName::LongPackageNameToFilename(Path,FPackageName::GetAssetPackageExtension());
 return UPackage::SavePackage(Pkg,BP,*File,Save)?0:3;
}

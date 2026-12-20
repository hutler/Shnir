#include "ShnirLibrary.h"
#include "GenericPlatform/GenericPlatformCrashContext.h"
#include "Modules/ModuleManager.h"
#include "shnir.hpp"

namespace { TUniquePtr<shnir::Client> Client; }

bool UShnirLibrary::InitializeShnir(const FString& Project,const FString& Build,bool Consent) {
 ShutdownShnir(false);
 FString Path=FPaths::ConvertRelativePathToFull(FPaths::ProjectSavedDir()/TEXT("Shnir"));
 Client=MakeUnique<shnir::Client>(TCHAR_TO_UTF8(*Path),TCHAR_TO_UTF8(*Project),TCHAR_TO_UTF8(*Build),Consent);
 if(!*Client){Client.Reset();return false;}
 FGenericCrashContext::SetGameData(TEXT("ShnirBuildId"),Build);
 return true;
}
bool UShnirLibrary::ShnirTag(const FString& Key,const FString& Value){
 return Client && Client->tag(TCHAR_TO_UTF8(*Key),TCHAR_TO_UTF8(*Value));
}
bool UShnirLibrary::ShnirContext(const FString& MapName){
 if(MapName.Len()>64 || !ShnirTag(TEXT("map"),MapName))return false;
 FGenericCrashContext::SetGameData(TEXT("ShnirMap"),MapName);
 return true;
}
bool UShnirLibrary::ShnirBreadcrumb(const FString& Category,const FString& Action){
 return Client && Client->breadcrumb(TCHAR_TO_UTF8(*Category),TCHAR_TO_UTF8(*Action));
}
bool UShnirLibrary::ShnirCapture(const FString& ErrorType,const FString& Message){
 return Client && Client->capture(TCHAR_TO_UTF8(*ErrorType),TCHAR_TO_UTF8(*Message));
}
void UShnirLibrary::ShutdownShnir(bool Revoke){
 if(!Client)return;
 if(Revoke)Client->revoke();
 Client.Reset();
 FGenericCrashContext::SetGameData(TEXT("ShnirBuildId"),TEXT(""));
 FGenericCrashContext::SetGameData(TEXT("ShnirMap"),TEXT(""));
}
class FShnirModule final : public IModuleInterface {
 void ShutdownModule() override{UShnirLibrary::ShutdownShnir(false);}
};
IMPLEMENT_MODULE(FShnirModule,ShnirUE)

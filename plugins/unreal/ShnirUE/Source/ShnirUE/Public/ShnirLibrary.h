#pragma once
#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "ShnirLibrary.generated.h"

UCLASS()
class SHNIRUE_API UShnirLibrary : public UBlueprintFunctionLibrary {
 GENERATED_BODY()
public:
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool InitializeShnir(const FString& Project, const FString& Build, bool Consent);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool InitializeShnirSession(const FString& Project, const FString& Build, bool Consent, const FString& Channel);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool ShnirTag(const FString& Key,const FString& Value);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool ShnirContext(const FString& MapName);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool ShnirGameField(const FString& Field,const FString& Label);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool ShnirBreadcrumb(const FString& Category,const FString& Action);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static bool ShnirCapture(const FString& ErrorType,const FString& Message);
 UFUNCTION(BlueprintCallable,Category="Shnir")
 static void ShutdownShnir(bool Revoke);
};

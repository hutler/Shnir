#pragma once
#include "CoreMinimal.h"
#include "Commandlets/Commandlet.h"
#include "MakeProbeCommandlet.generated.h"
UCLASS()
class UMakeProbeCommandlet : public UCommandlet {
 GENERATED_BODY()
public:
 UMakeProbeCommandlet();
 virtual int32 Main(const FString& Params) override;
};

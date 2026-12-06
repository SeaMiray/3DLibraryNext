#pragma once

#include "CoreMinimal.h"
#include "Engine/DataAsset.h"
#include "Engine/StaticMesh.h"
#include "LibraryNextPlacementAsset.generated.h"

UCLASS(BlueprintType)
class LIBRARYNEXTBRIDGERUNTIME_API ULibraryNextPlacementAsset : public UDataAsset
{
    GENERATED_BODY()

public:
    UPROPERTY(VisibleAnywhere, BlueprintReadOnly, Category = "Library")
    FGuid LibraryAssetId;

    UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Placement")
    TSoftObjectPtr<UStaticMesh> StaticMesh;

    UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Placement")
    TArray<FName> AreaIds;

    UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Placement", meta = (ClampMin = "0"))
    double SpawnWeight = 1.0;

    UPROPERTY(EditAnywhere, BlueprintReadOnly, Category = "Placement", meta = (ClampMin = "0", ClampMax = "90"))
    double MaxSlopeDegrees = 30.0;
};

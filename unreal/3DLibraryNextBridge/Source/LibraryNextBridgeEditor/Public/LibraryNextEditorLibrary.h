#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"
#include "Engine/StaticMesh.h"
#include "LibraryNextPlacementAsset.h"
#include "LibraryNextEditorLibrary.generated.h"

UCLASS()
class LIBRARYNEXTBRIDGEEDITOR_API ULibraryNextEditorLibrary : public UBlueprintFunctionLibrary
{
    GENERATED_BODY()

public:
    UFUNCTION(BlueprintCallable, Category = "Library")
    static bool IsCommandletMode();

    UFUNCTION(BlueprintCallable, Category = "Library")
    static FString Blake3Text(const FString& Text);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static FString Blake3File(const FString& Filename);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static bool IsAssetPackageDirty(const UObject* Asset);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static UObject* SnapshotCollision(UStaticMesh* Mesh);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static bool RestoreCollision(UStaticMesh* Mesh, const UObject* CollisionSnapshot);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static UObject* AssetPackage(UObject* Asset);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static bool AssignLibraryId(ULibraryNextPlacementAsset* Asset, const FString& AssetId);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static FString GetLibraryId(const ULibraryNextPlacementAsset* Asset);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static FString GetPlacementMeshPath(const ULibraryNextPlacementAsset* Asset);

    UFUNCTION(BlueprintCallable, Category = "Library")
    static void AssignPlacementMesh(ULibraryNextPlacementAsset* Asset, UStaticMesh* Mesh);
};

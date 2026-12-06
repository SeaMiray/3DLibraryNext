#include "LibraryNextEditorLibrary.h"

#include "GenericPlatform/GenericPlatformFile.h"
#include "HAL/PlatformFileManager.h"
#include "Hash/Blake3.h"
#include "Modules/ModuleManager.h"
#include "PhysicsEngine/BodySetup.h"
#include "UObject/Package.h"

IMPLEMENT_MODULE(FDefaultModuleImpl, LibraryNextBridgeEditor)

bool ULibraryNextEditorLibrary::IsCommandletMode()
{
    return IsRunningCommandlet();
}

FString ULibraryNextEditorLibrary::Blake3Text(const FString& Text)
{
    const FTCHARToUTF8 Utf8(*Text, Text.Len());
    return LexToString(FBlake3::HashBuffer(Utf8.Get(), Utf8.Length()));
}

FString ULibraryNextEditorLibrary::Blake3File(const FString& Filename)
{
    IPlatformFile& PlatformFile = FPlatformFileManager::Get().GetPlatformFile();
    const TUniquePtr<IFileHandle> File(PlatformFile.OpenRead(*Filename));
    if (!File)
    {
        return FString();
    }

    constexpr int64 BufferSize = 1024 * 1024;
    int64 Remaining = File->Size();
    if (Remaining < 0)
    {
        return FString();
    }

    TArray<uint8> Buffer;
    Buffer.SetNumUninitialized(BufferSize);
    FBlake3 Hash;
    while (Remaining > 0)
    {
        const int64 Length = FMath::Min(BufferSize, Remaining);
        if (!File->Read(Buffer.GetData(), Length))
        {
            return FString();
        }
        Hash.Update(Buffer.GetData(), Length);
        Remaining -= Length;
    }
    return LexToString(Hash.Finalize());
}

bool ULibraryNextEditorLibrary::IsAssetPackageDirty(const UObject* Asset)
{
    return Asset && Asset->GetOutermost()->IsDirty();
}

UObject* ULibraryNextEditorLibrary::SnapshotCollision(UStaticMesh* Mesh)
{
    UBodySetup* Body = Mesh ? Mesh->GetBodySetup() : nullptr;
    return Body ? DuplicateObject<UBodySetup>(Body, GetTransientPackage()) : nullptr;
}

bool ULibraryNextEditorLibrary::RestoreCollision(UStaticMesh* Mesh, const UObject* CollisionSnapshot)
{
    const UBodySetup* Snapshot = Cast<UBodySetup>(CollisionSnapshot);
    if (!Mesh || !Snapshot)
    {
        return false;
    }
    Mesh->CreateBodySetup();
    UBodySetup* Body = Mesh->GetBodySetup();
    if (!Body)
    {
        return false;
    }

    Body->Modify();
    Body->AggGeom = Snapshot->AggGeom;
    Body->DefaultInstance.CopyBodyInstancePropertiesFrom(&Snapshot->DefaultInstance);
    Body->CollisionTraceFlag = Snapshot->CollisionTraceFlag;
    Body->PhysMaterial = Snapshot->PhysMaterial;
    Body->bDoubleSidedGeometry = Snapshot->bDoubleSidedGeometry;
    Body->bGenerateMirroredCollision = Snapshot->bGenerateMirroredCollision;
    Body->bGenerateNonMirroredCollision = Snapshot->bGenerateNonMirroredCollision;
    Body->InvalidatePhysicsData();
    Body->CreatePhysicsMeshes();
    Mesh->MarkPackageDirty();
    return true;
}

UObject* ULibraryNextEditorLibrary::AssetPackage(UObject* Asset)
{
    return Asset ? Asset->GetOutermost() : nullptr;
}

bool ULibraryNextEditorLibrary::AssignLibraryId(ULibraryNextPlacementAsset* Asset, const FString& AssetId)
{
    FGuid Id;
    if (!Asset || !FGuid::ParseExact(AssetId, EGuidFormats::DigitsWithHyphens, Id)
        || (Asset->LibraryAssetId.IsValid() && Asset->LibraryAssetId != Id))
    {
        return false;
    }
    Asset->Modify();
    Asset->LibraryAssetId = Id;
    Asset->MarkPackageDirty();
    return true;
}

FString ULibraryNextEditorLibrary::GetLibraryId(const ULibraryNextPlacementAsset* Asset)
{
    return Asset && Asset->LibraryAssetId.IsValid()
        ? Asset->LibraryAssetId.ToString(EGuidFormats::DigitsWithHyphens).ToLower()
        : FString();
}

FString ULibraryNextEditorLibrary::GetPlacementMeshPath(const ULibraryNextPlacementAsset* Asset)
{
    return Asset && !Asset->StaticMesh.IsNull() ? Asset->StaticMesh.ToSoftObjectPath().ToString() : FString();
}

void ULibraryNextEditorLibrary::AssignPlacementMesh(ULibraryNextPlacementAsset* Asset, UStaticMesh* Mesh)
{
    if (Asset)
    {
        Asset->Modify();
        Asset->StaticMesh = Mesh;
        Asset->MarkPackageDirty();
    }
}

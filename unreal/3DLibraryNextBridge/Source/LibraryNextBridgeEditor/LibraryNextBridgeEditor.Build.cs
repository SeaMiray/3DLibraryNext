using UnrealBuildTool;

public class LibraryNextBridgeEditor : ModuleRules
{
    public LibraryNextBridgeEditor(ReadOnlyTargetRules Target) : base(Target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PrivateDependencyModuleNames.AddRange(
            new[] { "Core", "CoreUObject", "Engine", "PhysicsCore", "UnrealEd", "LibraryNextBridgeRuntime" });
    }
}

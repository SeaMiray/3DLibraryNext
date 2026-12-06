"""Applies verified static mesh deliveries on the Unreal Editor thread."""

from pathlib import Path, PurePosixPath
import posixpath
import re
import shutil
import stat
import uuid

import unreal

from .merge import choose
from .protocol import CHANNELS, path_key

ASSETS = unreal.EditorAssetLibrary
NATIVE = unreal.LibraryNextEditorLibrary
MATERIALS = unreal.MaterialEditingLibrary
OWNER = "LibraryNextOwner"
CHECKPOINT = "LibraryNextCheckpoint"


class ImportFailure(RuntimeError):
    def __init__(self, code, message, retryable=False):
        super().__init__(message)
        self.code = code
        self.retryable = retryable


def insist(condition, code, message, retryable=False):
    if not condition:
        raise ImportFailure(code, message, retryable)


def source_package(envelope, root, spool):
    root = root.resolve()
    stage = spool / envelope["delivery_id"]
    stage.mkdir(parents=True, exist_ok=True)
    stage = stage.resolve()
    insist(stage.is_relative_to(spool.resolve()), "source_path", "Staging directory escaped the spool")
    paths = {}
    for index, file in enumerate(envelope["source"]["files"]):
        relative = file["path"]
        source = (root / relative).resolve()
        insist(source.is_relative_to(root), "source_path", f"Source escaped paired library: {relative}")
        suffix = PurePosixPath(relative).suffix.lower()
        if not re.fullmatch(r"\.[a-z0-9]{1,8}", suffix):
            suffix = ".bin"
        target = stage / f"{index:04}{suffix}"
        insist(target.resolve().is_relative_to(stage), "source_path", f"Staging path escaped: {relative}")
        if not verified(target, file):
            insist(source.is_file(), "missing_source", f"Source file missing: {relative}", True)
            insist(source.stat().st_size == file["byte_length"], "source_changed", f"Source size mismatch: {relative}")
            temporary = target.with_name(f".{uuid.uuid4().hex}.part")
            try:
                shutil.copyfile(source, temporary)
                insist(verified(temporary, file), "source_changed", f"Source hash mismatch: {relative}")
                temporary.replace(target)
            finally:
                temporary.unlink(missing_ok=True)
        paths[relative] = target
    return paths


def verified(path, file):
    return path.is_file() and path.stat().st_size == file["byte_length"] and (
        NATIVE.blake3_file(str(path)).lower() == file["blake3"])


def object_path(obj):
    return obj.get_path_name() if obj else None


def load_asset(path):
    return ASSETS.load_asset(path) if path and ASSETS.does_asset_exist(path) else None


def material_slot_key(material):
    imported = str(material.get_editor_property("imported_material_slot_name"))
    name = str(material.get_editor_property("material_slot_name"))
    return path_key(imported if imported not in ("", "None") else name)


def mesh_slots(mesh):
    slots = {}
    for index, material in enumerate(mesh.get_editor_property("static_materials")):
        key = material_slot_key(material)
        insist(key not in slots, "ownership_conflict", f"Mesh has ambiguous material slot {key}")
        slots[key] = (index, material)
    return slots


def inspect_writable(asset, project_path):
    path = asset.get_path_name()
    insist(not NATIVE.is_asset_package_dirty(asset), "dirty_package", f"Save or revert the pending UE edits for {path}", True)
    package = path.split(".", 1)[0]
    if package.startswith("/Game/"):
        disk_path = (project_path / "Content" / package.removeprefix("/Game/")).with_suffix(".uasset")
        if disk_path.exists():
            insist(bool(disk_path.stat().st_mode & stat.S_IWRITE), "read_only", f"Check out or unlock {path}", True)
    else:
        raise ImportFailure("ownership_conflict", f"Managed asset moved outside /Game: {path}")


def stable_name(prefix, value):
    readable = re.sub(r"[^A-Za-z0-9_]", "_", value)[:24].strip("_") or "asset"
    return f"{prefix}_{readable}_{NATIVE.blake3_text(value)[:12]}"


class Target:
    def __init__(self, session, role, name, expected_class):
        self.session = session
        self.role = role
        self.name = name
        self.expected_class = expected_class
        self.owner = f"{session.envelope['asset_id']}:{session.envelope['profile']['id']}:{role}"
        prior_path, self.previous = session.ledger.managed(session.envelope, role)
        path = f"{session.folder}/{name}.{name}"
        found = load_asset(prior_path) if prior_path else load_asset(path)
        if found is not None and (not isinstance(found, expected_class)
                                  or ASSETS.get_metadata_tag(found, unreal.Name(OWNER)) != self.owner):
            raise ImportFailure("ownership_conflict", f"Another asset occupies {found.get_path_name()}")
        planned_before_crash = role in session.progress.get("plans", {})
        if found is None and (prior_path or planned_before_crash):
            found = self._find_moved()
            insist(found is not None or not prior_path, "ownership_conflict", f"Managed asset is missing: {prior_path}")
        self.obj = found
        self.path = object_path(found) or path
        if found is not None:
            inspect_writable(found, session.project_path)
        else:
            insist(not ASSETS.does_asset_exist(self.path), "ownership_conflict", f"Another asset occupies {self.path}")

    def _find_moved(self):
        registry = unreal.AssetRegistryHelpers.get_asset_registry()
        expected_name = str(self.expected_class.static_class().get_name())
        matches = []
        for data in registry.get_assets_by_path(unreal.Name("/Game"), recursive=True):
            if str(data.asset_class_path.asset_name) != expected_name:
                continue
            asset = data.get_asset()
            if asset and ASSETS.get_metadata_tag(asset, unreal.Name(OWNER)) == self.owner:
                matches.append(asset)
                if len(matches) > 1:
                    raise ImportFailure("ownership_conflict", f"More than one asset has the owner tag for {self.role}")
        return next(iter(matches), None)


class ImportSession:
    def __init__(self, ledger, receipt, envelope, progress, profile, project_path):
        self.ledger = ledger
        self.receipt = receipt
        self.envelope = envelope
        self.progress = progress
        self.profile = profile
        self.project_path = project_path
        asset_folder = f"A_{envelope['asset_id'].replace('-', '')}"
        profile_folder = stable_name("P", envelope["profile"]["id"])
        self.folder = f"{profile['destination']}/{profile_folder}/{asset_folder}"
        self.files = {file["path"]: file for file in envelope["source"]["files"]}
        self.mesh_editor = unreal.get_editor_subsystem(unreal.StaticMeshEditorSubsystem)
        self.asset_tools = unreal.AssetToolsHelpers.get_asset_tools()
        self.parent = load_asset(profile["parent_material"])
        insist(isinstance(self.parent, unreal.Material), "missing_parent",
               f"Configure a base material at {profile['parent_material']}", True)
        parameters = {path_key(str(name)) for name in MATERIALS.get_texture_parameter_names(self.parent)}
        for name in profile["texture_parameters"].values():
            insist(path_key(name) in parameters, "unknown_parameter", f"Parent material has no texture parameter {name}")
        self.areas = self._area_ids()
        self.mesh = Target(self, "mesh", "SM_Mesh", unreal.StaticMesh)
        self.data = Target(self, "data_asset", "DA_Placement", unreal.LibraryNextPlacementAsset)
        self.textures = {}
        self.instances = self._material_targets()

    def _area_ids(self):
        dictionary = {path_key(area) for area in self.profile["area_ids"]}
        areas = []
        for incoming in self.envelope["placement"]["area_ids"]:
            key = path_key(incoming)
            insist(key in dictionary, "unknown_area", f"Unknown placement area {incoming}")
            areas.append(key)
        return areas

    def _material_targets(self):
        instances = {}
        declared_slots = set()
        source = PurePosixPath(self.envelope["source"]["entrypoint"])
        for binding in self.envelope["material_bindings"]:
            slot = binding["slot"]
            destination_slot = path_key(self.profile.get("slot_aliases", {}).get(slot, slot))
            insist(destination_slot not in declared_slots, "unknown_slot",
                   f"More than one binding targets slot {destination_slot}")
            declared_slots.add(destination_slot)
            instance_role = f"mi:{destination_slot}"
            instance = Target(self, instance_role, stable_name("MI", destination_slot), unreal.MaterialInstanceConstant)
            channels = {}
            for channel in CHANNELS:
                path = binding[channel]
                if path is not None:
                    logical_path = posixpath.relpath(path, str(source.parent))
                    role = f"texture:{channel}:{path_key(logical_path)}"
                    if role not in self.textures:
                        name = stable_name("T", f"{channel}_{logical_path}")
                        self.textures[role] = (path, channel, Target(self, role, name, unreal.Texture2D))
                    channels[channel] = role
            instances[destination_slot] = (instance, channels)
        return instances

    def _fields(self, prefix, previous, current, desired, new):
        pending, baseline = {}, dict(previous)
        for key, wanted in desired.items():
            stored = previous.get(key, current.get(key))
            pending[key], baseline[key] = choose(
                f"{prefix}.{key}", stored, current.get(key), wanted, new, self.receipt["conflicts"],
            )
        return pending, baseline

    def _ready(self, target, stage, read):
        if stage in self.progress.get("saved", {}):
            insist(target.obj is not None, "ownership_conflict", f"Asset disappeared after checkpoint: {target.path}")
            return True
        plan = self.progress.get("plans", {}).get(stage)
        marker = f"{self.envelope['delivery_id']}:{stage}"
        if plan and target.obj is not None and ASSETS.get_metadata_tag(target.obj, unreal.Name(CHECKPOINT)) == marker:
            current = read(target.obj)
            for field, desired in plan["expected"].items():
                if current.get(field) != desired:
                    self.receipt["conflicts"].append({"field": f"{target.role}.{field}",
                        "previous": plan["before"].get(field), "current": current.get(field), "desired": desired})
            target.previous = plan["baseline"]
            self.ledger.mark_saved(self.envelope, self.receipt, self.progress, stage,
                                   target.role, target.path, target.previous)
            return True
        return False

    def _plan(self, stage, before, expected, baseline):
        self.ledger.mark_started(self.receipt, self.progress, stage, {
            "before": before, "expected": expected, "baseline": baseline,
        })

    def _save(self, target, stage, obj, read):
        marker = f"{self.envelope['delivery_id']}:{stage}"
        path = object_path(obj)
        insist(path == target.path, "ownership_conflict", f"Unreal created an unexpected asset path: {path}")
        plan = self.progress["plans"][stage]
        actual = read(obj)
        for key, expected in plan["expected"].items():
            insist(actual.get(key) == expected, "verify_failed", f"Unreal did not retain {stage}.{key}")
        ASSETS.set_metadata_tag(obj, unreal.Name(OWNER), target.owner)
        ASSETS.set_metadata_tag(obj, unreal.Name(CHECKPOINT), marker)
        insist(ASSETS.save_loaded_asset(obj, only_if_is_dirty=False), "save_failed", f"Unable to save {path}", True)
        target.obj = obj
        target.previous = plan["baseline"]
        self.ledger.mark_saved(self.envelope, self.receipt, self.progress, stage,
                               target.role, path, target.previous)
        return obj

    def _import(self, target, source, options=None, factory=None):
        package, name = target.path.rsplit(".", 1)
        task = unreal.AssetImportTask()
        task.set_editor_property("filename", str(source))
        task.set_editor_property("destination_path", package.rsplit("/", 1)[0])
        task.set_editor_property("destination_name", name)
        task.set_editor_property("automated", True)
        task.set_editor_property("replace_existing", target.obj is not None)
        task.set_editor_property("replace_existing_settings", False)
        task.set_editor_property("save", False)
        if options is not None:
            task.set_editor_property("options", options)
        if factory is not None:
            task.set_editor_property("factory", factory)
        self.asset_tools.import_asset_tasks([task])
        imported = list(task.get_objects())
        insist(len(imported) == 1 and isinstance(imported[0], target.expected_class),
               "import_failed", f"Expected exactly one {target.expected_class.__name__} for {source.name}")
        insist(object_path(imported[0]) == target.path, "ownership_conflict", f"Importer did not use {target.path}")
        return imported[0]

    def _create(self, target, factory):
        package, name = target.path.rsplit(".", 1)
        obj = self.asset_tools.create_asset(name, package.rsplit("/", 1)[0], target.expected_class, factory)
        insist(obj is not None, "create_failed", f"Could not create {target.path}")
        return obj

    def _fbx_options(self, initial):
        options = unreal.FbxImportUI()
        for name, value in {
            "automated_import_should_detect_type": False,
            "mesh_type_to_import": unreal.FBXImportType.FBXIT_STATIC_MESH,
            "original_import_type": unreal.FBXImportType.FBXIT_STATIC_MESH,
            "import_mesh": True, "import_as_skeletal": False, "import_animations": False,
            "import_materials": False, "import_textures": False,
        }.items():
            options.set_editor_property(name, value)
        data = options.get_editor_property("static_mesh_import_data")
        for name, value in {
            "combine_meshes": True, "convert_scene": True, "convert_scene_unit": True,
            "force_front_x_axis": self.profile.get("force_front_x_axis", False),
            "import_uniform_scale": self.profile.get("import_uniform_scale", 1.0),
            "auto_generate_collision": initial and self.profile["collision"] == "generate_initial",
            "build_nanite": self.profile["nanite"],
        }.items():
            data.set_editor_property(name, value)
        return options

    def _nanite(self, obj):
        return self.mesh_editor.get_nanite_settings(obj).get_editor_property("enabled")

    def _verify_slots(self, mesh):
        slots = mesh_slots(mesh)
        missing = self.instances.keys() - slots.keys()
        insist(not missing, "unknown_slot", f"FBX material slots not found: {', '.join(sorted(missing))}")
        return slots

    def apply_mesh(self, path, digest):
        target = self.mesh
        stage = "mesh"
        if self._ready(target, stage, lambda obj: {"nanite": self._nanite(obj)}):
            self._verify_slots(target.obj)
            return
        old = target.obj
        before = {"nanite": self._nanite(old)} if old else {}
        expected, baseline = self._fields("mesh", target.previous, before, {"nanite": self.profile["nanite"]}, old is None)
        needs_import = old is None or target.previous.get("source_hash") != digest
        prior_slots = mesh_slots(old) if old and needs_import else {}
        collision = NATIVE.snapshot_collision(old) if old and needs_import else None
        baseline["source_hash"] = digest
        self._plan(stage, before, expected, baseline)
        try:
            obj = self._import(target, path, self._fbx_options(old is None), unreal.FbxFactory()) if needs_import else old
            current_slots = self._verify_slots(obj)
            removed = prior_slots.keys() - current_slots.keys()
            insist(not removed, "ownership_conflict", f"Cannot preserve removed UE material slots: {', '.join(sorted(removed))}")
            if prior_slots:
                updated = list(obj.get_editor_property("static_materials"))
                for key, (_, previous_slot) in prior_slots.items():
                    index, current_slot = current_slots[key]
                    for field in ("material_slot_name", "material_interface", "overlay_material_interface", "uv_channel_data"):
                        current_slot.set_editor_property(field, previous_slot.get_editor_property(field))
                    updated[index] = current_slot
                obj.set_editor_property("static_materials", updated)
            if collision is not None:
                insist(NATIVE.restore_collision(obj, collision), "ownership_conflict", "Could not restore manual collision")
            if self._nanite(obj) != expected["nanite"]:
                nanite = self.mesh_editor.get_nanite_settings(obj)
                nanite.set_editor_property("enabled", expected["nanite"])
                self.mesh_editor.set_nanite_settings(obj, nanite, apply_changes=True)
        except Exception:
            if old is not None and NATIVE.is_asset_package_dirty(old):
                unreal.EditorLoadingAndSavingUtils.reload_packages(
                    [NATIVE.asset_package(old)], unreal.ReloadPackagesInteractionMode.ASSUME_POSITIVE)
            raise
        self._save(target, stage, obj, lambda mesh: {"nanite": self._nanite(mesh)})

    def _read_texture(self, obj):
        return {"srgb": obj.get_editor_property("srgb"),
                "compression": str(obj.get_editor_property("compression_settings")),
                "flip_green": obj.get_editor_property("flip_green_channel")}

    def apply_texture(self, target, path, channel, digest):
        stage = target.role
        if self._ready(target, stage, self._read_texture):
            return
        old = target.obj
        before = self._read_texture(old) if old else {}
        original_compression = old.get_editor_property("compression_settings") if old else None
        wanted_compression = {
            "base_color": unreal.TextureCompressionSettings.TC_DEFAULT,
            "normal": unreal.TextureCompressionSettings.TC_NORMALMAP,
            "orm": unreal.TextureCompressionSettings.TC_MASKS,
        }[channel]
        desired = {"srgb": channel == "base_color", "compression": str(wanted_compression)}
        if channel == "normal":
            from_blender = self.envelope["conversion_recipe"].startswith("blender-fbx-static-v1")
            desired["flip_green"] = self.profile.get("normal_flip_green", from_blender)
        expected, baseline = self._fields(stage, target.previous, before, desired, old is None)
        baseline["source_hash"] = digest
        self._plan(stage, before, expected, baseline)
        changed = old is None or target.previous.get("source_hash") != digest
        obj = self._import(target, path, factory=unreal.TextureFactory()) if changed else old
        obj.set_editor_property("srgb", expected["srgb"])
        compression = wanted_compression if expected["compression"] == desired["compression"] else original_compression
        obj.set_editor_property("compression_settings", compression)
        if "flip_green" in expected:
            obj.set_editor_property("flip_green_channel", expected["flip_green"])
        self._save(target, stage, obj, self._read_texture)

    def _read_mi(self, obj):
        values = {"parent": object_path(obj.get_editor_property("parent"))}
        for channel, name in self.profile["texture_parameters"].items():
            values[channel] = object_path(MATERIALS.get_material_instance_texture_parameter_value(obj, unreal.Name(name)))
        return values

    def apply_mi(self, target, channels):
        stage = target.role
        if self._ready(target, stage, self._read_mi):
            return
        old = target.obj
        before = self._read_mi(old) if old else {}
        names = self.profile["texture_parameters"]
        desired = {"parent": object_path(self.parent)}
        for channel in CHANNELS:
            desired[channel] = (self.textures[channels[channel]][2].path if channel in channels else
                                object_path(MATERIALS.get_material_default_texture_parameter_value(
                                    self.parent, unreal.Name(names[channel]))))
        expected, baseline = self._fields(stage, target.previous, before, desired, old is None)
        if expected["parent"] != desired["parent"]:
            self.receipt["objects"][target.role] = target.path
            return
        self._plan(stage, before, expected, baseline)
        obj = old or self._create(target, unreal.MaterialInstanceConstantFactoryNew())
        if object_path(obj.get_editor_property("parent")) != expected["parent"]:
            MATERIALS.set_material_instance_parent(obj, self.parent)
        for channel in CHANNELS:
            key = unreal.Name(names[channel])
            current = MATERIALS.get_material_instance_texture_parameter_value(obj, key)
            if object_path(current) != expected[channel]:
                insist(MATERIALS.set_material_instance_texture_parameter_value(obj, key, load_asset(expected[channel])),
                       "material_binding", f"Failed to set {names[channel]} on {target.path}")
        MATERIALS.update_material_instance(obj)
        self._save(target, stage, obj, self._read_mi)

    def _read_slots(self, obj):
        return {key: object_path(material.get_editor_property("material_interface"))
                for key, (_, material) in mesh_slots(obj).items()}

    def apply_slots(self):
        stage = "mesh_slots"
        target = self.mesh
        if not self.instances or self._ready(target, stage, self._read_slots):
            return
        slots = self._verify_slots(target.obj)
        before = self._read_slots(target.obj)
        desired = {slot: data[0].path for slot, data in self.instances.items() if data[0].obj}
        prior = {key: target.previous[key] for key in before if key in target.previous}
        expected, managed = self._fields(stage, prior, before, desired, not bool(prior))
        self._plan(stage, before, expected, {**target.previous, **managed})
        for slot, material in expected.items():
            if before[slot] != material:
                target.obj.set_material(slots[slot][0], load_asset(material))
        self._save(target, stage, target.obj, self._read_slots)

    def _read_data(self, obj):
        return {"static_mesh": (NATIVE.get_placement_mesh_path(obj) or None),
                "area_ids": [path_key(str(v)) for v in obj.get_editor_property("area_ids")],
                "spawn_weight": obj.get_editor_property("spawn_weight"),
                "max_slope_degrees": obj.get_editor_property("max_slope_degrees")}

    def apply_data(self):
        target = self.data
        stage = target.role
        if self._ready(target, stage, self._read_data):
            return
        old = target.obj
        before = self._read_data(old) if old else {}
        source = self.envelope["placement"]
        defaults = self.profile["placement_defaults"]
        desired = {"static_mesh": self.mesh.path, "area_ids": self.areas}
        for field, input_key in (("spawn_weight", "spawn_weight"), ("max_slope_degrees", "max_slope_deg")):
            desired[field] = defaults[input_key] if source[input_key] is None else source[input_key]
        expected, baseline = self._fields(stage, target.previous, before, desired, old is None)
        self._plan(stage, before, expected, baseline)
        if old is None:
            factory = unreal.DataAssetFactory()
            factory.set_editor_property("data_asset_class", unreal.LibraryNextPlacementAsset)
            obj = self._create(target, factory)
        else:
            obj = old
        insist(NATIVE.assign_library_id(obj, self.envelope["asset_id"]), "ownership_conflict", f"Unexpected library ID on {target.path}")
        for field, value in expected.items():
            if old is None or before[field] != value:
                if field == "static_mesh":
                    NATIVE.assign_placement_mesh(obj, load_asset(value))
                else:
                    obj.set_editor_property(field, value)
        self._save(target, stage, obj, self._read_data)


def apply(ledger, receipt, envelope, progress, profile, root, staging, project_path):
    session = ImportSession(ledger, receipt, envelope, progress, profile, project_path)
    files = source_package(envelope, root, staging)
    entrypoint = envelope["source"]["entrypoint"]
    session.apply_mesh(files[entrypoint], session.files[entrypoint]["blake3"])
    for path, channel, target in session.textures.values():
        session.apply_texture(target, files[path], channel, session.files[path]["blake3"])
    for target, channels in session.instances.values():
        session.apply_mi(target, channels)
    session.apply_slots()
    session.apply_data()

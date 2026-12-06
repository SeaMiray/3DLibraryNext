"""Load one immutable library snapshot and write its measurements and previews."""

import json
import math
from pathlib import Path
import re
import sys

import bpy
from mathutils import Vector


RECIPE = "blender-static-v1"
FRAME_SIZE = 256
FRAME_COUNT = 24


def diagnostic(code, message, ref=None):
    return {"code": code, "ref": ref, "message": message}


def write_json(path, data):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(
        json.dumps(data, ensure_ascii=False, allow_nan=False) + "\n", encoding="utf-8"
    )
    temporary.replace(path)


def contained_path(path, root):
    try:
        return path.resolve().relative_to(root).as_posix()
    except (OSError, ValueError):
        return None


def open_scene(entrypoint):
    extension = entrypoint.suffix.lower()
    if extension == ".blend":
        result = bpy.ops.wm.open_mainfile(filepath=str(entrypoint), load_ui=False, use_scripts=False)
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        scene = bpy.context.scene
        scene.unit_settings.system = "METRIC"
        scene.unit_settings.scale_length = 1.0
        if extension in {".glb", ".gltf"}:
            result = bpy.ops.import_scene.gltf(filepath=str(entrypoint))
        elif extension == ".fbx":
            result = bpy.ops.import_scene.fbx(filepath=str(entrypoint), use_anim=False)
        elif extension == ".obj":
            result = bpy.ops.wm.obj_import(filepath=str(entrypoint), forward_axis="NEGATIVE_Z", up_axis="Y")
        else:
            raise ValueError(f"Unsupported model extension: {extension}")
    if "FINISHED" not in result:
        raise ValueError(f"Blender could not open {entrypoint.name}")


def measurement_scale(entrypoint, override):
    if override is not None:
        if isinstance(override, bool) or not isinstance(override, (int, float)):
            raise ValueError("unit_scale_cm must be a positive finite number")
        if not math.isfinite(override) or override <= 0:
            raise ValueError("unit_scale_cm must be a positive finite number")
        return override, "profile"
    if entrypoint.suffix.lower() == ".obj":
        return None, "unknown"
    settings = bpy.context.scene.unit_settings
    if settings.system == "NONE":
        return None, "unknown"
    return 100 * settings.scale_length, "file"


def mesh_instances(depsgraph):
    for instance in depsgraph.object_instances:
        obj = instance.object
        if instance.show_self and obj.type == "MESH" and not obj.hide_render:
            yield obj, instance.matrix_world.copy()


def original_material(material):
    if material is not None and material.is_evaluated:
        return material.original
    return material


def include_vertices(mesh, transform, minima, maxima):
    for vertex in mesh.vertices:
        position = transform @ vertex.co
        if not all(math.isfinite(component) for component in position):
            raise ValueError(f"Mesh {mesh.name} has a non-finite vertex position")
        for axis, component in enumerate(position):
            minima[axis] = min(minima[axis], component)
            maxima[axis] = max(maxima[axis], component)


ROLE_INPUTS = {
    "Base Color": "base_color",
    "Normal": "normal",
    "Roughness": "roughness",
    "Metallic": "metallic",
    "Emission Color": "emissive",
    "Alpha": "opacity",
}

NAME_ROLES = {
    "orm": "orm", "occlusionroughnessmetallic": "orm",
    "basecolor": "base_color", "basecolour": "base_color", "albedo": "base_color",
    "diffuse": "base_color", "bc": "base_color", "normal": "normal", "nrm": "normal",
    "roughness": "roughness", "rough": "roughness", "metallic": "metallic",
    "metalness": "metallic", "ao": "ao", "occlusion": "ao",
    "emissive": "emissive", "emission": "emissive", "opacity": "opacity",
}

IMAGE_EXTENSIONS = {".png", ".jpg", ".jpeg", ".tga", ".tif", ".tiff", ".bmp", ".webp", ".exr", ".hdr"}


def named_texture(filename):
    tokens = re.findall(r"[a-z0-9]+", Path(filename).stem.lower())
    for count in (2, 1):
        if len(tokens) >= count:
            role = NAME_ROLES.get("".join(tokens[-count:]))
            if role:
                return "".join(tokens[:-count]), role
    return "", None


def load_companion(path, role):
    image = bpy.data.images.load(str(path), check_existing=False)
    if role != "base_color" and role != "emissive":
        image.colorspace_settings.name = "Non-Color"
    return image


def bind_companion_maps(entrypoint, files, diagnostics):
    if entrypoint.suffix.lower() not in {".fbx", ".obj"}:
        return
    materials = [material for material in bpy.data.materials if material.use_nodes and material.node_tree]
    source_prefix = "".join(re.findall(r"[a-z0-9]+", entrypoint.stem.lower()))
    by_prefix = {}
    for path in files:
        prefix, role = named_texture(path.name)
        if role:
            by_prefix.setdefault((prefix, role), []).append(path)
    for material in materials:
        prefix = "".join(re.findall(r"[a-z0-9]+", material.name.lower()))
        tree = material.node_tree
        shader = next((node for node in tree.nodes if node.type == "BSDF_PRINCIPLED"), None)
        if shader is None:
            continue
        for role, inputs in (
            ("base_color", ("Base Color",)), ("normal", ("Normal",)), ("orm", ("Roughness", "Metallic"))
        ):
            candidates = by_prefix.get((prefix, role), [])
            if not candidates and len(materials) == 1:
                candidates = by_prefix.get((source_prefix, role), [])
            available = [name for name in inputs if not shader.inputs[name].is_linked]
            image = None
            if role == "normal" and not available and len(candidates) == 1:
                socket = shader.inputs["Normal"]
                normal_node = socket.links[0].from_node
                imported = next(linked_images(socket, set()), None)
                if imported and Path(bpy.path.abspath(imported.filepath)).resolve() == candidates[0].resolve():
                    imported.colorspace_settings.name = "Non-Color"
                    if normal_node.type == "BUMP":
                        available.append("Normal")
                        image = imported
                elif normal_node.type == "NORMAL_MAP" and not normal_node.inputs["Color"].is_linked:
                    available.append("Normal")
            if not available:
                continue
            if len(candidates) != 1:
                if candidates:
                    diagnostics.append(diagnostic("texture_ambiguous", f"Multiple {role} matches", material.name))
                continue
            path = candidates[0]
            try:
                if image is None:
                    image = load_companion(path, role)
            except RuntimeError as error:
                diagnostics.append(diagnostic("texture_unreadable", str(error), path.name))
                continue
            texture = tree.nodes.new("ShaderNodeTexImage")
            texture.image = image
            if role == "orm":
                separate = tree.nodes.new("ShaderNodeSeparateColor")
                tree.links.new(texture.outputs["Color"], separate.inputs["Color"])
                for name in available:
                    channel = "Green" if name == "Roughness" else "Blue"
                    tree.links.new(separate.outputs[channel], shader.inputs[name])
            elif role == "normal":
                normal = tree.nodes.new("ShaderNodeNormalMap")
                tree.links.new(texture.outputs["Color"], normal.inputs["Color"])
                tree.links.new(normal.outputs["Normal"], shader.inputs["Normal"])
            else:
                tree.links.new(texture.outputs["Color"], shader.inputs["Base Color"])


def linked_images(socket, visited):
    if socket.as_pointer() in visited:
        return
    visited.add(socket.as_pointer())
    for link in socket.links:
        node = link.from_node
        if node.type == "TEX_IMAGE" and node.image is not None:
            yield node.image
        elif node.type in {"NORMAL_MAP", "BUMP", "SEPXYZ", "SEPARATE_COLOR", "SEPRGB", "REROUTE"}:
            for input_socket in node.inputs:
                yield from linked_images(input_socket, visited)


def material_images(materials, diagnostics):
    images = {}
    supported_nodes = {
        "OUTPUT_MATERIAL", "BSDF_PRINCIPLED", "TEX_IMAGE", "NORMAL_MAP", "BUMP",
        "SEPXYZ", "SEPARATE_COLOR", "SEPRGB", "REROUTE", "TEX_COORD", "UVMAP",
        "MAPPING", "VALUE", "RGB", "VERTEX_COLOR", "ATTRIBUTE",
    }
    for material in sorted(materials, key=lambda item: item.name):
        if not material.use_nodes or material.node_tree is None:
            continue
        nodes = material.node_tree.nodes
        for node in nodes:
            if node.type == "TEX_IMAGE" and node.image is not None:
                images.setdefault(node.image, set())
            if node.type == "BSDF_PRINCIPLED":
                for name, role in ROLE_INPUTS.items():
                    socket = node.inputs.get(name)
                    if socket is not None:
                        for image in linked_images(socket, set()):
                            images.setdefault(image, set()).add(role)
        unsupported = sorted({
            node.bl_idname for node in nodes
            if node.type not in supported_nodes
            and not (node.type == "GROUP" and node.node_tree and node.node_tree.name.startswith("glTF Material Output"))
        })
        if unsupported:
            diagnostics.append(diagnostic(
                "material_nodes_outside_pbr_contract",
                "Material uses nodes outside the portable PBR contract: " + ", ".join(unsupported),
                material.name,
            ))
    return images


def texture_info(image, roles, root, diagnostics):
    packed = bool(image.packed_file) or bool(image.packed_files)
    source_name = image.filepath or image.name
    _, name_role = named_texture(source_name)
    if name_role == "orm" or {"ao", "roughness", "metallic"} <= roles:
        semantic = "orm"
    elif len(roles) == 1:
        semantic = next(iter(roles))
    else:
        semantic = name_role or "unknown"
    color_name = image.colorspace_settings.name.casefold()
    color_space = "srgb" if color_name == "srgb" else "linear" if (
        color_name == "non-color" or color_name.startswith("linear")
    ) else "unknown"
    reference = f"embedded:{image.name}" if packed else image.name
    relative = None
    readable = packed or image.source == "GENERATED"
    if image.filepath and not packed and image.source != "GENERATED":
        path = Path(bpy.path.abspath(image.filepath, library=image.library))
        relative = contained_path(path, root)
        if relative is None:
            diagnostics.append(diagnostic("texture_outside_snapshot", "Texture is outside the source snapshot", reference))
        elif not path.is_file():
            diagnostics.append(diagnostic("texture_missing", "Texture file is missing", relative))
        else:
            readable = True
    width, height = tuple(image.size) if readable else (0, 0)
    return {
        "ref": reference, "path": relative, "semantic": semantic, "width_px": width or None,
        "height_px": height or None, "color_space": color_space,
    }


def empty_analysis():
    return {
        "status": "failed",
        "analyzer_version": f"{RECIPE}/{bpy.app.version_string}",
        "unit_source": "unknown",
        "bounds_min_cm": None,
        "bounds_max_cm": None,
        "size_cm": None,
        "vertices": None,
        "triangles": None,
        "meshes": [],
        "textures": [],
        "diagnostics": [],
    }


def analyze(root, scale, unit_source, entrypoint=None):
    result = empty_analysis()
    result["unit_source"] = unit_source
    diagnostics = result["diagnostics"]
    for library in bpy.data.libraries:
        path = Path(bpy.path.abspath(library.filepath, library=library.parent))
        if contained_path(path, root) is None:
            raise ValueError(f"Linked Blender library is outside the source snapshot: {library.name}")
        if not path.is_file():
            diagnostics.append(diagnostic("blend_library_missing", "Linked Blender library is missing", library.name))

    files = [
        path for path in sorted(root.rglob("*"))
        if path.suffix.lower() in IMAGE_EXTENSIONS and path.is_file() and contained_path(path, root)
    ]
    if entrypoint is not None:
        bind_companion_maps(entrypoint, files, diagnostics)
    minima = [math.inf] * 3
    maxima = [-math.inf] * 3
    vertices = triangles = 0
    materials = set()
    mesh_records = []
    depsgraph = bpy.context.evaluated_depsgraph_get()
    for obj, transform in mesh_instances(depsgraph):
        mesh = obj.to_mesh(preserve_all_data_layers=True, depsgraph=depsgraph)
        try:
            mesh.calc_loop_triangles()
            include_vertices(mesh, transform, minima, maxima)
            vertices += len(mesh.vertices)
            triangles += len(mesh.loop_triangles)
            mesh_records.append({
                "name": obj.name,
                "uv_sets": [uv.name for uv in mesh.uv_layers],
                "slots": [slot.name for slot in obj.material_slots],
            })
            materials.update(original_material(slot.material) for slot in obj.material_slots if slot.material is not None)
        finally:
            obj.to_mesh_clear()
    if triangles == 0:
        raise ValueError("The active view layer has no visible mesh faces")
    if scale is None:
        diagnostics.append(diagnostic("unit_unknown", "Set the asset unit before using measured dimensions"))
    else:
        result["bounds_min_cm"] = [value * scale for value in minima]
        result["bounds_max_cm"] = [value * scale for value in maxima]
        result["size_cm"] = [(maximum - minimum) * scale for minimum, maximum in zip(minima, maxima)]

    objects = bpy.context.scene.objects
    if any(obj.type == "ARMATURE" or obj.animation_data is not None for obj in objects):
        diagnostics.append(diagnostic("static_pose_only", "Analysis uses the current static pose"))
    if any(obj.type in {"CURVE", "SURFACE", "FONT", "VOLUME", "POINTCLOUD", "GREASEPENCIL"} for obj in objects):
        diagnostics.append(diagnostic("unsupported_geometry", "Convert non-mesh geometry to a mesh for inclusion"))
    images = material_images(materials, diagnostics)
    textures = [
        texture_info(image, roles, root, diagnostics)
        for image, roles in sorted(images.items(), key=lambda item: item[0].name)
    ]
    represented = {texture["path"] for texture in textures}
    for path in files:
        relative = contained_path(path, root)
        if relative in represented:
            continue
        _, role = named_texture(path.name)
        try:
            image = load_companion(path, role) if role else bpy.data.images.load(str(path), check_existing=False)
        except RuntimeError as error:
            diagnostics.append(diagnostic("texture_unreadable", str(error), relative))
            continue
        try:
            textures.append(texture_info(image, set(), root, diagnostics))
        finally:
            bpy.data.images.remove(image)
    result.update(
        status="ready",
        vertices=vertices,
        triangles=triangles,
        meshes=sorted(mesh_records, key=lambda record: record["name"]),
        textures=textures,
    )
    if diagnostics:
        result["status"] = "partial"
    return result, minima, maxima


def make_stage():
    source_graph = bpy.context.evaluated_depsgraph_get()
    stage = bpy.data.scenes.new("Library preview")
    baked = {}
    for original, transform in mesh_instances(source_graph):
        key = original.as_pointer()
        if key not in baked:
            mesh = bpy.data.meshes.new_from_object(original, preserve_all_data_layers=True, depsgraph=source_graph)
            for index, slot in enumerate(original.material_slots):
                if index < len(mesh.materials):
                    mesh.materials[index] = original_material(slot.material)
            baked[key] = mesh
        obj = bpy.data.objects.new(original.name, baked[key])
        stage.collection.objects.link(obj)
        obj.matrix_world = transform
    return stage


def camera_basis(frame):
    azimuth = math.radians(frame * 15)
    elevation = math.radians(20)
    direction = Vector((
        math.cos(elevation) * math.sin(azimuth),
        -math.cos(elevation) * math.cos(azimuth),
        math.sin(elevation),
    ))
    rotation = (-direction).to_track_quat("-Z", "Y")
    return direction, rotation


def render_frames(output, minima, maxima, *, engine="BLENDER_EEVEE_NEXT"):
    stage = make_stage()
    center = (Vector(minima) + Vector(maxima)) * 0.5
    corners = [
        Vector((x, y, z)) - center
        for x in (minima[0], maxima[0])
        for y in (minima[1], maxima[1])
        for z in (minima[2], maxima[2])
    ]
    radius = max(corner.length for corner in corners)
    if radius <= 0:
        raise ValueError("Mesh has zero extent")

    camera_data = bpy.data.cameras.new("Orthographic")
    camera = bpy.data.objects.new("Preview camera", camera_data)
    stage.collection.objects.link(camera)
    stage.camera = camera
    camera_data.type = "ORTHO"
    camera_data.clip_start = max(radius * 0.01, 0.000001)
    camera_data.clip_end = max(radius * 12, camera_data.clip_start * 10)
    views = [camera_basis(index) for index in range(FRAME_COUNT)]
    half_extent = max(
        abs((rotation.inverted() @ corner)[axis])
        for _, rotation in views for corner in corners for axis in (0, 1)
    )
    camera_data.ortho_scale = 2 * half_extent * 1.08

    for name, direction, energy, color in (
        ("Key", (0.75, -1, 1.25), 12.0, (1, 0.95, 0.88)),
        ("Fill", (-1, -0.25, 0.65), 5.4, (0.84, 0.91, 1)),
        ("Rim", (0.35, 1, 0.9), 6.6, (1, 1, 1)),
    ):
        data = bpy.data.lights.new(name, "AREA")
        data.energy = energy * radius * radius
        data.color = color
        data.shape = "DISK"
        data.size = radius * 1.8
        light = bpy.data.objects.new(name, data)
        stage.collection.objects.link(light)
        light.location = center + Vector(direction).normalized() * (radius * 2.6)
        light.rotation_euler = (center - light.location).to_track_quat("-Z", "Y").to_euler()

    world = bpy.data.worlds.new("Preview world")
    world.use_nodes = True
    background = world.node_tree.nodes.get("Background")
    background.inputs["Color"].default_value = (0.22, 0.22, 0.22, 1)
    background.inputs["Strength"].default_value = 0.4
    stage.world = world
    stage.render.engine = engine
    if engine == "CYCLES":
        stage.cycles.device = "CPU"
        stage.cycles.samples = 8
        stage.cycles.use_denoising = True
    else:
        stage.eevee.taa_render_samples = 32
    stage.render.resolution_x = stage.render.resolution_y = FRAME_SIZE
    stage.render.resolution_percentage = 100
    stage.render.film_transparent = True
    stage.render.image_settings.file_format = "PNG"
    stage.render.image_settings.color_mode = "RGBA"
    stage.render.image_settings.color_depth = "8"
    stage.view_settings.view_transform = "Standard"
    stage.view_settings.exposure = 0
    stage.view_settings.gamma = 1
    for index, (direction, rotation) in enumerate(views):
        camera.location = center + direction * (radius * 4)
        camera.rotation_euler = rotation.to_euler()
        stage.render.filepath = str(output / f"frame-{index:02}.png")
        print(f"progress frame {index + 1:02}/{FRAME_COUNT}", flush=True)
        status = bpy.ops.render.render(scene=stage.name, write_still=True)
        if "FINISHED" not in status:
            raise RuntimeError(f"Rendering stopped at frame {index}")
    print("progress done", flush=True)


def main():
    if "--" not in sys.argv or len(sys.argv) != sys.argv.index("--") + 2:
        raise ValueError("Usage: blender --background --disable-autoexec --python worker.py -- request.json")
    request = json.loads(Path(sys.argv[-1]).read_text(encoding="utf-8-sig"))
    entrypoint = Path(request["entrypoint"]).resolve(strict=True)
    root = Path(request.get("source_dir", entrypoint.parent)).resolve(strict=True)
    output = Path(request["output_dir"]).resolve()
    output.mkdir(parents=True, exist_ok=True)
    engine = {"eevee": "BLENDER_EEVEE_NEXT", "cycles_cpu": "CYCLES"}.get(request.get("engine", "eevee"))
    if engine is None:
        raise ValueError("Invalid preview engine")
    if contained_path(entrypoint, root) is None:
        raise ValueError("Entrypoint is outside the source snapshot")
    print("progress analysis", flush=True)
    try:
        open_scene(entrypoint)
        scale, unit_source = measurement_scale(entrypoint, request.get("unit_scale_cm"))
        analysis, minima, maxima = analyze(root, scale, unit_source, entrypoint)
        write_json(output / "analysis.json", analysis)
    except Exception as error:
        failed = empty_analysis()
        failed["diagnostics"].append(diagnostic("analysis_failed", str(error) or type(error).__name__, entrypoint.name))
        write_json(output / "analysis.json", failed)
        raise
    if request.get("render", True):
        try:
            if any(item["code"] == "texture_outside_snapshot" for item in analysis["diagnostics"]):
                raise ValueError("Move external textures into the source snapshot before rendering")
            render_frames(output, minima, maxima, engine=engine)
        except Exception as error:
            write_json(output / "render-error.json", {
                "code": "render_failed", "message": str(error) or type(error).__name__,
            })
            raise
    else:
        print("progress done", flush=True)


if __name__ == "__main__":
    main()

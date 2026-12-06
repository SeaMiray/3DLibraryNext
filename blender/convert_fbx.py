"""Freeze one supported static scene as FBX and UE material-binding images."""

import hashlib
import json
from pathlib import Path
import re
import struct
import sys
import zlib

import bpy

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import worker


class ConversionError(ValueError):
    pass


def input_link(socket):
    if socket.is_linked:
        source = socket.links[0].from_socket
        if source.node.type == "REROUTE":
            return input_link(source.node.inputs[0])
        return source
    return None


def image_from(source, slot, role, first_uv):
    if source is None or source.node.type != "TEX_IMAGE" or source.node.image is None:
        raise ConversionError(f"{slot}: {role} must use a static image")
    node = source.node
    vector = input_link(node.inputs["Vector"])
    if vector and (
        vector.node.type != "UVMAP" or vector.node.uv_map not in {"", first_uv}
    ):
        raise ConversionError(f"{slot}: {role} uses a texture coordinate transform or a secondary UV set")
    image = node.image
    if image.source != "FILE" or len(image.packed_files) > 1:
        raise ConversionError(f"{slot}: {role} uses an unsupported image source")
    return image


def rgb8(value):
    return round(max(0, min(1, value)) * 255)


def srgb8(value):
    value = max(0, min(1, value))
    return rgb8(12.92 * value if value <= 0.0031308 else 1.055 * value ** (1 / 2.4) - 0.055)


def single_pixel_png(color):
    def chunk(tag, content):
        return (
            struct.pack(">I", len(content)) + tag + content
            + struct.pack(">I", zlib.crc32(tag + content))
        )

    return (
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes([0, *color]))) + chunk(b"IEND", b"")
    )


def image_bytes(image, root):
    if image.packed_file:
        data = image.packed_file.data
        extension = Path(image.filepath or image.name).suffix.lower()
    else:
        path = Path(bpy.path.abspath(image.filepath, library=image.library))
        if not worker.contained_path(path, root) or not path.is_file():
            raise ConversionError(f"Image is unavailable inside the snapshot: {image.name}")
        data = path.read_bytes()
        extension = path.suffix.lower()
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return ".png", data
    if data.startswith(b"\xff\xd8"):
        return ".jpg", data
    if extension == ".tga" and len(data) >= 18 and data[2] in {2, 3, 10, 11}:
        return extension, data
    raise ConversionError(f"Unsupported image interchange format: {image.name}")


def write_map(output, root, slot, role, image_or_color):
    if image_or_color is None:
        return None
    if isinstance(image_or_color, tuple):
        suffix, data = ".png", single_pixel_png(image_or_color)
    else:
        suffix, data = image_bytes(image_or_color, root)
    relative = Path("textures") / (slot + "_" + role + suffix)
    (output / relative).write_bytes(data)
    return relative.as_posix()


def orm_channel(source, slot, channel, first_uv):
    if source.node.type != "SEPARATE_COLOR" or source.name != channel or source.node.mode != "RGB":
        raise ConversionError(f"{slot}: packed ORM requires RGB channels (R=AO, G=roughness, B=metallic)")
    return image_from(input_link(source.node.inputs["Color"]), slot, "ORM", first_uv)


def orm_map(shader, tree, slot, first_uv):
    roughness = shader.inputs["Roughness"]
    metallic = shader.inputs["Metallic"]
    roughness_link = input_link(roughness)
    metallic_link = input_link(metallic)
    ao_link = None
    for node in tree.nodes:
        if node.type == "GROUP" and node.node_tree and node.node_tree.name.startswith("glTF Material Output"):
            if node.inputs.get("Occlusion") is not None:
                ao_link = input_link(node.inputs["Occlusion"])
    if roughness_link is None and metallic_link is None and ao_link is None:
        return (255, rgb8(roughness.default_value), rgb8(metallic.default_value))
    if roughness_link is None or metallic_link is None:
        raise ConversionError(f"{slot}: provide roughness and metallic in one packed ORM image")
    image = orm_channel(roughness_link, slot, "Green", first_uv)
    if image != orm_channel(metallic_link, slot, "Blue", first_uv):
        raise ConversionError(f"{slot}: roughness and metallic reference different images")
    if ao_link is not None and image != orm_channel(ao_link, slot, "Red", first_uv):
        raise ConversionError(f"{slot}: occlusion references a different image")
    return image


def material_maps(material, first_uv):
    if not material.use_nodes or not material.node_tree:
        return tuple(srgb8(c) for c in material.diffuse_color[:3]), None, (
            255, rgb8(material.roughness), rgb8(material.metallic),
        )
    tree = material.node_tree
    output = next((node for node in tree.nodes if node.type == "OUTPUT_MATERIAL" and node.is_active_output), None)
    shader_link = input_link(output.inputs["Surface"]) if output is not None else None
    slot = material.name
    if shader_link is None or shader_link.node.type != "BSDF_PRINCIPLED":
        raise ConversionError(f"{slot}: expected a single Principled BSDF")
    shader = shader_link.node
    for name in ("Coat Weight", "Sheen Weight", "Transmission Weight", "Subsurface Weight", "Emission Strength"):
        socket = shader.inputs[name]
        if socket.is_linked or socket.default_value > 0.000001:
            if name == "Emission Strength" and not socket.is_linked:
                emission = shader.inputs["Emission Color"]
                if not emission.is_linked and not any(emission.default_value[:3]):
                    continue
            raise ConversionError(f"{slot}: the target does not define {name}")
    alpha = shader.inputs["Alpha"]
    if alpha.is_linked or alpha.default_value < 0.999999:
        raise ConversionError(f"{slot}: the target requires an opaque material")
    base = shader.inputs["Base Color"]
    base_link = input_link(base)
    base_map = (
        image_from(base_link, slot, "Base Color", first_uv)
        if base_link else tuple(srgb8(component) for component in base.default_value[:3])
    )
    normal_map = None
    normal_link = input_link(shader.inputs["Normal"])
    if normal_link:
        normal = normal_link.node
        if normal.type == "NORMAL_MAP" and not normal.inputs["Color"].is_linked:
            normal_map = None
        elif (
            normal.type != "NORMAL_MAP" or normal.space != "TANGENT"
            or normal.uv_map not in {"", first_uv}
            or normal.inputs["Strength"].is_linked or abs(normal.inputs["Strength"].default_value - 1) > 0.001
        ):
            raise ConversionError(f"{slot}: expected a tangent normal image at full strength on the first UV set")
        else:
            normal_map = image_from(input_link(normal.inputs["Color"]), slot, "Normal", first_uv)
    return base_map, normal_map, orm_map(shader, tree, slot, first_uv)


def mesh_at_origin(stage):
    layer = stage.view_layers[0]
    with bpy.context.temp_override(scene=stage, view_layer=layer):
        bpy.ops.object.select_all(action="SELECT")
        layer.objects.active = next(iter(stage.objects))
        bpy.ops.object.transform_apply(location=True, rotation=True, scale=True, isolate_users=True)
        if len(stage.objects) > 1:
            bpy.ops.object.join()
        return layer.objects.active


def fill_empty_slots(mesh):
    if len(mesh.materials) == 0 or any(material is None for material in mesh.materials):
        neutral = bpy.data.materials.new("LibraryDefault")
        if len(mesh.materials) == 0:
            mesh.materials.append(neutral)
        else:
            for index, material in enumerate(mesh.materials):
                if material is None:
                    mesh.materials[index] = neutral


def slot_name(name):
    if re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,47}", name):
        return name
    prefix = re.sub(r"[^A-Za-z0-9]+", "_", name).strip("_")[:30] or "Material"
    suffix = hashlib.sha256(name.encode("utf-8")).hexdigest()[:10]
    return f"M_{prefix}_{suffix}"


def prepare_materials(mesh, output, root):
    fill_empty_slots(mesh)
    first_uv = mesh.uv_layers[0].name if mesh.uv_layers else ""
    bindings = []
    assigned = set()
    for material in dict.fromkeys(mesh.materials):
        slot = slot_name(material.name)
        if slot.casefold() in assigned:
            raise ConversionError(f"Ambiguous exported material slot name: {slot}")
        assigned.add(slot.casefold())
        base, normal, orm = material_maps(material, first_uv)
        bindings.append({
            "slot": slot,
            "base_color": write_map(output, root, slot, "base_color", base),
            "normal": write_map(output, root, slot, "normal", normal),
            "orm": write_map(output, root, slot, "orm", orm),
        })
        export_material = material
        if material.library is not None:
            export_material = material.copy()
            for index, current in enumerate(mesh.materials):
                if current == material:
                    mesh.materials[index] = export_material
        export_material.name = slot
        if export_material.name != slot:
            raise ConversionError(f"Could not reserve exported material slot: {slot}")
        # The Editor resolves textures from the manifest without trusting FBX paths.
        export_material.use_nodes = False
    return bindings


def convert(entrypoint, root, output, unit_override):
    worker.open_scene(entrypoint)
    scale, unit_source = worker.measurement_scale(entrypoint, unit_override)
    if scale is None:
        raise ConversionError("Specify the asset unit before sending to Unreal")
    analysis, _, _ = worker.analyze(root, scale, unit_source, entrypoint)
    if analysis["diagnostics"]:
        details = "; ".join(f"{item['code']}: {item['ref'] or item['message']}" for item in analysis["diagnostics"])
        raise ConversionError(details)
    stage = worker.make_stage()
    stage.unit_settings.system = "METRIC"
    stage.unit_settings.scale_length = scale / 100
    obj = mesh_at_origin(stage)
    obj.name = "LibraryMesh"
    (output / "textures").mkdir()
    bindings = prepare_materials(obj.data, output, root)
    entrypoint = "LibraryMesh.fbx"
    with bpy.context.temp_override(scene=stage, view_layer=stage.view_layers[0]):
        result = bpy.ops.export_scene.fbx(
            filepath=str(output / entrypoint), object_types={"MESH"}, axis_forward="-Y", axis_up="Z",
            bake_anim=False, apply_scale_options="FBX_SCALE_UNITS", path_mode="STRIP",
        )
    if "FINISHED" not in result:
        raise ConversionError("FBX export did not finish")
    worker.write_json(output / "conversion.json", {
        "entrypoint": entrypoint,
        "material_bindings": bindings,
    })


def main():
    if "--" not in sys.argv or len(sys.argv) != sys.argv.index("--") + 2:
        raise ValueError("Pass the conversion request JSON path after --")
    request = json.loads(Path(sys.argv[-1]).read_text(encoding="utf-8-sig"))
    root = Path(request["source_dir"]).resolve(strict=True)
    entrypoint = Path(request["entrypoint"]).resolve(strict=True)
    output = Path(request["output_dir"]).resolve()
    if not worker.contained_path(entrypoint, root) or worker.contained_path(output, root) is not None:
        raise ValueError("Entrypoint must be in source_dir and output_dir must be outside it")
    output.mkdir(parents=True, exist_ok=True)
    if any(output.iterdir()):
        raise ValueError("Conversion output directory must be empty")
    try:
        print("progress conversion", flush=True)
        convert(entrypoint, root, output, request.get("unit_scale_cm"))
        print("progress done", flush=True)
    except Exception as error:
        worker.write_json(output / "conversion-error.json", {
            "code": "conversion_failed",
            "message": str(error) or type(error).__name__,
        })
        raise


if __name__ == "__main__":
    main()

"""Generate the same oriented two-material building in four interchange formats."""

from pathlib import Path
import struct
import sys
import zlib

import bpy


def write_png(path, pixel_at):
    size = 32

    def chunk(tag, content):
        return (
            struct.pack(">I", len(content)) + tag + content
            + struct.pack(">I", zlib.crc32(tag + content))
        )

    pixels = b"".join(
        b"\x00" + b"".join(bytes(pixel_at(x, y)) for x in range(size)) for y in range(size)
    )
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(pixels))
        + chunk(b"IEND", b"")
    )


def textures(folder):
    specs = (
        ("Facade_BaseColor.png", lambda x, y: (154, 105, 69) if (y // 4) % 2 else (197, 158, 117)),
        ("Facade_Normal.png", lambda x, y: (128 + 12 * (-1) ** (x // 4), 128, 254)),
        ("Facade_ORM.png", lambda x, y: (min(255, 120 + x * 4), 100 + y * 3, 30 + x * 5)),
    )
    result = []
    for name, pixel_at in specs:
        path = folder / name
        write_png(path, pixel_at)
        result.append(bpy.data.images.load(str(path)))
    return result


def building_materials(folder):
    base, normal, orm = textures(folder)
    normal.colorspace_settings.name = orm.colorspace_settings.name = "Non-Color"
    facade = bpy.data.materials.new("Facade")
    facade.use_nodes = True
    tree = facade.node_tree
    shader = tree.nodes.get("Principled BSDF")
    for name, image in (("Base Color", base), ("Normal", normal), ("ORM", orm)):
        node = tree.nodes.new("ShaderNodeTexImage")
        node.name = name
        node.label = name
        node.image = image
    normal_map = tree.nodes.new("ShaderNodeNormalMap")
    tree.links.new(tree.nodes["Base Color"].outputs["Color"], shader.inputs["Base Color"])
    tree.links.new(tree.nodes["Normal"].outputs["Color"], normal_map.inputs["Color"])
    tree.links.new(normal_map.outputs["Normal"], shader.inputs["Normal"])
    separate = tree.nodes.new("ShaderNodeSeparateColor")
    tree.links.new(tree.nodes["ORM"].outputs["Color"], separate.inputs["Color"])
    tree.links.new(separate.outputs["Green"], shader.inputs["Roughness"])
    tree.links.new(separate.outputs["Blue"], shader.inputs["Metallic"])
    gltf_output = bpy.data.node_groups.new("glTF Material Output", "ShaderNodeTree")
    gltf_output.interface.new_socket(name="Occlusion", in_out="INPUT", socket_type="NodeSocketFloat")
    metadata = tree.nodes.new("ShaderNodeGroup")
    metadata.node_tree = gltf_output
    tree.links.new(separate.outputs["Red"], metadata.inputs["Occlusion"])

    plinth = bpy.data.materials.new("Plinth")
    plinth.use_nodes = True
    plinth.diffuse_color = (0.065, 0.10, 0.13, 1)
    plinth.node_tree.nodes.get("Principled BSDF").inputs["Base Color"].default_value = plinth.diffuse_color
    return facade, plinth


def create_building(folder):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.unit_settings.system = "METRIC"
    scene.unit_settings.scale_length = 1.0
    vertices, faces, slots = [], [], []
    for limits, material in (
        ((-0.50, 0.50, -0.40, 0.40, -0.20, 0.00), 1),
        ((-0.43, 0.43, -0.34, 0.34, 0.00, 0.76), 0),
        ((0.16, 0.29, -0.39, -0.34, 0.02, 0.48), 1),
        ((-0.46, 0.46, -0.37, 0.38, 0.76, 0.90), 0),
    ):
        left, right, front, back, bottom, top = limits
        offset = len(vertices)
        vertices.extend((
            (left, front, bottom), (right, front, bottom), (right, back, bottom), (left, back, bottom),
            (left, front, top), (right, front, top), (right, back, top), (left, back, top),
        ))
        for face in ((3, 2, 1, 0), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)):
            faces.append(tuple(offset + index for index in face))
            slots.append(material)
    mesh = bpy.data.meshes.new("GroundedBuilding")
    mesh.from_pydata(vertices, [], faces)
    mesh.update()
    for material in building_materials(folder):
        mesh.materials.append(material)
    uv = mesh.uv_layers.new(name="UVMap")
    for polygon, slot in zip(mesh.polygons, slots):
        polygon.material_index = slot
        for index, coordinate in zip(polygon.loop_indices, ((0, 0), (1, 0), (1, 1), (0, 1))):
            uv.data[index].uv = coordinate
    obj = bpy.data.objects.new("GroundedBuilding", mesh)
    scene.collection.objects.link(obj)
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)


def write_format(path):
    if path.suffix == ".glb":
        result = bpy.ops.export_scene.gltf(
            filepath=str(path), export_format="GLB", export_animations=False,
        )
        for image in bpy.data.images:
            if image.filepath and image.name.startswith("Facade_"):
                Path(image.filepath).unlink()
    elif path.suffix == ".fbx":
        result = bpy.ops.export_scene.fbx(
            filepath=str(path), axis_forward="-Y", axis_up="Z",
            apply_scale_options="FBX_SCALE_UNITS", bake_anim=False, path_mode="RELATIVE",
        )
    elif path.suffix == ".obj":
        result = bpy.ops.wm.obj_export(
            filepath=str(path), forward_axis="NEGATIVE_Z", up_axis="Y",
            export_pbr_extensions=True, path_mode="RELATIVE",
        )
    else:
        for image in bpy.data.images:
            if image.filepath and image.name.startswith("Facade_"):
                image.filepath = "//" + Path(image.filepath).name
        bpy.context.preferences.filepaths.save_version = 0
        result = bpy.ops.wm.save_as_mainfile(filepath=str(path), relative_remap=False)
    if "FINISHED" not in result or not path.is_file():
        raise RuntimeError(f"Could not create {path}")


def main():
    if "--" not in sys.argv or len(sys.argv) != sys.argv.index("--") + 2:
        raise ValueError("Pass the fixture output directory after --")
    output = Path(sys.argv[-1]).resolve()
    for extension in ("glb", "fbx", "obj", "blend"):
        folder = output / f"Building_{extension.upper()}"
        folder.mkdir(parents=True, exist_ok=True)
        create_building(folder)
        path = folder / f"Building.{extension}"
        write_format(path)
        print(f"fixture {path}", flush=True)


if __name__ == "__main__":
    main()

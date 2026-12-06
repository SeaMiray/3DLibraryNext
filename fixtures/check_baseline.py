"""Check the Blender measurements, orientation and material contracts."""

from pathlib import Path
import argparse
import hashlib
import json
import sys

import bpy
from mathutils import Vector

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "blender"))
import worker


def assert_expected(values, expected):
    if values is None or len(values) != len(expected) or any(abs(a - b) > 0.1 for a, b in zip(values, expected)):
        raise AssertionError(f"Expected {expected} ±0.1, got {values}")


def verify_front():
    expected_normal = Vector((0, -1, 0))
    graph = bpy.context.evaluated_depsgraph_get()
    for obj, transform in worker.mesh_instances(graph):
        mesh = obj.to_mesh()
        try:
            normal_transform = transform.to_3x3().inverted_safe().transposed()
            for polygon in mesh.polygons:
                center = transform @ polygon.center
                if 0.159 < center.x < 0.291 and abs(center.y + 0.39) < 0.001 and 0.019 < center.z < 0.481:
                    normal = (normal_transform @ polygon.normal).normalized()
                    if normal.dot(expected_normal) > 0.999:
                        return
        finally:
            obj.to_mesh_clear()
    raise AssertionError("The entrance is missing from the right side of the -Y facade, or its normal is reversed")


def check(entrypoint, output, engine):
    worker.open_scene(entrypoint)
    scale, source = worker.measurement_scale(entrypoint, None)
    if entrypoint.suffix == ".obj":
        unscaled, _, _ = worker.analyze(entrypoint.parent, scale, source)
        if unscaled["unit_source"] != "unknown" or unscaled["size_cm"] is not None:
            raise AssertionError("OBJ dimensions must remain unset until the unit is specified")
        scale, source = worker.measurement_scale(entrypoint, 100)
    analysis, minima, maxima = worker.analyze(entrypoint.parent, scale, source, entrypoint)
    assert_expected(analysis["bounds_min_cm"], (-50, -40, -20))
    assert_expected(analysis["bounds_max_cm"], (50, 40, 90))
    assert_expected(analysis["size_cm"], (100, 80, 110))
    if analysis["triangles"] != 48:
        raise AssertionError(f"Expected 48 triangles, got {analysis['triangles']}")
    names = {slot for mesh in analysis["meshes"] for slot in mesh["slots"]}
    if names != {"Facade", "Plinth"}:
        raise AssertionError(f"Expected Facade and Plinth slots, got {names}")
    roles = {texture["semantic"] for texture in analysis["textures"] if texture["color_space"] == "linear"}
    if not {"orm", "normal"} <= roles:
        raise AssertionError(f"Expected non-color ORM and normal data, got {analysis['textures']}")
    verify_front()
    print(f"checked {entrypoint.suffix}: {analysis['size_cm']}, min {analysis['bounds_min_cm']}, {names}", flush=True)
    if output is not None:
        output.mkdir(parents=True, exist_ok=True)
        worker.render_frames(output, minima, maxima, engine=engine)
        digests = set()
        for index in range(worker.FRAME_COUNT):
            frame = output / f"frame-{index:02}.png"
            data = frame.read_bytes()
            if len(data) < 26 or data[16:24] != b"\x00\x00\x01\x00" * 2 or data[25] != 6:
                raise AssertionError(f"Expected 256×256 RGBA PNG: {frame}")
            digests.add(hashlib.sha256(data).digest())
        if len(digests) != worker.FRAME_COUNT:
            raise AssertionError("The asymmetric baseline must produce 24 distinct camera views")


def check_package(root, label, engine):
    package_dir = root / label
    package = json.loads((package_dir / "conversion.json").read_text(encoding="utf-8"))
    bindings = {binding["slot"]: binding for binding in package["material_bindings"]}
    if set(bindings) != {"Facade", "Plinth"}:
        raise AssertionError(f"{label}: expected both converted slot names")
    facade = bindings["Facade"]
    if not all(facade.get(role) for role in ("base_color", "normal", "orm")):
        raise AssertionError(f"{label}: expected all three Facade maps")
    for binding in bindings.values():
        for key in ("base_color", "normal", "orm"):
            if binding[key] is not None and not (package_dir / binding[key]).is_file():
                raise AssertionError(f"{label}: missing {binding[key]}")
    check(package_dir / package["entrypoint"], None, engine)

    orm = bpy.data.images.load(str(package_dir / facade["orm"]))
    orm.colorspace_settings.name = "Non-Color"
    pixel = tuple(round(channel * 255) for channel in orm.pixels[:3])
    if any(abs(channel - expected) > 1 for channel, expected in zip(pixel, (120, 193, 30))):
        raise AssertionError(f"{label}: ORM channels changed during conversion: {pixel}")
    bpy.data.images.remove(orm)
    print(f"checked converted {label}: retained dimensions, origin, orientation, slots and ORM channels", flush=True)


def main():
    if "--" not in sys.argv:
        raise ValueError("Pass the fixture directory and optional frame output directory after --")
    parser = argparse.ArgumentParser()
    parser.add_argument("fixture_dir", type=Path)
    parser.add_argument("frame_output", type=Path, nargs="?")
    parser.add_argument("--format", choices=("glb", "fbx", "obj", "blend"))
    parser.add_argument("--cpu", action="store_true", help="Use Cycles CPU to check projection without a GPU")
    parser.add_argument("--conversion-dir", type=Path)
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    source = options.fixture_dir.resolve(strict=True)
    frames = options.frame_output.resolve() if options.frame_output is not None else None
    engine = "CYCLES" if options.cpu else "BLENDER_EEVEE_NEXT"
    for extension in (options.format,) if options.format else ("glb", "fbx", "obj", "blend"):
        folder = f"Building_{extension.upper()}"
        path = source / folder / f"Building.{extension}"
        check(path, frames / folder if frames is not None else None, engine)
        if options.conversion_dir is not None:
            check_package(options.conversion_dir, extension, engine)


if __name__ == "__main__":
    main()

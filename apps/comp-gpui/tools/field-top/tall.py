"""Renders what stands on the field and hides the carpet from above, white on black, at the size and
place of the touchscreen's field pictures:
blender -b --factory-startup -P tools/field-top/tall.py -- FIELD.glb
"""

import math
import sys
from pathlib import Path

import bmesh
import bpy
import numpy as np

PX_PER_M = 1280 / (8.069 + 2 * 0.5)
SIZE = (1280, 2476)
TALL = ("Hub", "Tower", "Trench")
LOW = ("Floor", "Depot", "Bump")
HUB_POLES_FROM_M = 1.835
GAP_PX = 11
OUT = Path(__file__).resolve().parents[2] / "crates/app/assets/field/tall.png"


def glowing(name, strength):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    nodes = material.node_tree.nodes
    nodes.clear()
    emission = nodes.new("ShaderNodeEmission")
    emission.inputs["Strength"].default_value = strength
    output = nodes.new("ShaderNodeOutputMaterial")
    material.node_tree.links.new(emission.outputs[0], output.inputs["Surface"])
    return material


def see_through(material):
    nodes = material.node_tree.nodes if material else []
    return any(n.type == "BSDF_PRINCIPLED" and n.inputs["Alpha"].default_value < 1 for n in nodes)


bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=sys.argv[sys.argv.index("--") + 1])
scene = bpy.context.scene
white, black = glowing("tall", 1), glowing("low", 0)
for part in [o for o in scene.objects if o.type == "MESH"]:
    tall = any(name in part.name for name in TALL)
    if "Tag" in part.name or not (tall or any(name in part.name for name in LOW)):
        bpy.data.objects.remove(part)
        continue
    clear = {i for i, slot in enumerate(part.material_slots) if see_through(slot.material)}
    part.data = part.data.copy()
    mesh = bmesh.new()
    mesh.from_mesh(part.data)

    def left_out(face):
        lowest = min((part.matrix_world @ v.co).z for v in face.verts)
        return face.material_index in clear or "Hub" in part.name and lowest > HUB_POLES_FROM_M

    bmesh.ops.delete(mesh, geom=[f for f in mesh.faces if left_out(f)], context="FACES")
    for face in mesh.faces:
        face.material_index = 0
    mesh.to_mesh(part.data)
    mesh.free()
    part.data.materials.clear()
    part.data.materials.append(white if tall else black)

camera = bpy.data.cameras.new("above")
camera.type, camera.ortho_scale, camera.clip_end = "ORTHO", SIZE[1] / PX_PER_M, 50
above = bpy.data.objects.new("above", camera)
above.location, above.rotation_euler = (0, 0, 20), (0, 0, -math.pi / 2)
scene.collection.objects.link(above)
scene.camera = above
render = scene.render
render.engine, scene.cycles.samples, scene.cycles.use_denoising = "CYCLES", 64, False
render.resolution_x, render.resolution_y, render.resolution_percentage = *SIZE, 100
scene.view_settings.view_transform = "Raw"
render.image_settings.file_format, render.image_settings.color_mode = "PNG", "BW"
render.image_settings.compression, render.dither_intensity = 100, 0
render.filepath = str(OUT)
bpy.ops.render.render(write_still=True)

picture = bpy.data.images.load(str(OUT))
picture.colorspace_settings.name = "Non-Color"
pixels = np.empty(SIZE[0] * SIZE[1] * 4, np.float32)
picture.pixels.foreach_get(pixels)
tall = pixels.reshape(SIZE[1], SIZE[0], 4)[..., 0]


def spread(tall, pick):
    for axis in (0, 1):
        tall = pick.reduce([np.roll(tall, by, axis) for by in range(-(GAP_PX // 2), GAP_PX // 2 + 1)])
    return tall


# Slits in a tower's foot and beside a hub's opening would let specks of the glow through.
closed = spread(spread(tall, np.maximum), np.minimum)
pixels[:] = np.dstack([closed, closed, closed, np.ones_like(closed)]).ravel()
picture.pixels.foreach_set(pixels)
picture.save()

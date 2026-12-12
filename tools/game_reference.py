r"""Game reference for Anvil's Gun Maker.

Reads a gun (or magazine) from YOUR OWN copy of Footlong's content pack
(footlong.base.hdog) and writes, to a local cache that never leaves this PC:

  <cache>/<Name>.glb    the item's visible meshes, in the prefab's space
  <cache>/<Name>.json   its grab points (+ the game hand pose each one uses),
                        muzzle and magazine well
  <cache>/poses/<pose>.json   hand poses (26 bones, right hand)
  <cache>/prefabs.json  what can be fetched: every item (by RefId) and the
                        hand prefabs (--list-prefabs)
  <cache>/hands/<glove>.json  the game's gloves/hands as skinned meshes (--hands):
                        vertices, bone weights and bind poses on the 26 OpenXR
                        bones, so an editor can pose them with any game hand pose

The first run indexes the pack (a minute or two; HdogViewer's catalog, kept in
%LOCALAPPDATA%\HdogViewer\cache). The reader modules (hdogview/) sit next to
this script; --viewer is only needed to use another copy.

Everything is converted to glTF space (meters, Y up, right-handed): Unity
position (x, y, z) -> (-x, y, z), rotation (x, y, z, w) -> (x, -y, -z, w).

Anvil shows these as see-through references; they are never written into
exported .mustard packs (packs only name the game item by its RefId).

usage:
  python game_reference.py [--pack <footlong.base.hdog>] [--viewer <HdogViewer dir>]
                           --out <cache dir> (--setup | --ref extref://footlong.base/G17Gen3 ... | --pose NAME ...
                           | --all-poses | --hands | --prefab <container guid>/<GameObject name> ... | --list-prefabs)

  --setup = --list-prefabs --list-poses --all-poses --hands (everything an editor needs, ~1 min)
  --pack defaults to %USERPROFILE%\Desktop\game\obb\footlong.base.hdog
"""
from __future__ import annotations

import argparse
import io
import json
import math
import os
import re
import struct
import sys

# ------------------------------------------------------------------ math (Unity space)


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz)


def qrot(q, v):
    x, y, z, w = q
    vx, vy, vz = v
    # t = 2 * cross(q.xyz, v)
    tx, ty, tz = 2 * (y * vz - z * vy), 2 * (z * vx - x * vz), 2 * (x * vy - y * vx)
    return (vx + w * tx + (y * tz - z * ty), vy + w * ty + (z * tx - x * tz), vz + w * tz + (x * ty - y * tx))


class Xf:
    """Unity TRS (no shear: scale is applied per axis before rotating)."""

    def __init__(self, p=(0.0, 0.0, 0.0), r=(0.0, 0.0, 0.0, 1.0), s=(1.0, 1.0, 1.0)):
        self.p, self.r, self.s = tuple(p), tuple(r), tuple(s)

    def point(self, v):
        v = (v[0] * self.s[0], v[1] * self.s[1], v[2] * self.s[2])
        v = qrot(self.r, v)
        return (v[0] + self.p[0], v[1] + self.p[1], v[2] + self.p[2])

    def dir(self, v):
        v = (v[0] / (self.s[0] or 1), v[1] / (self.s[1] or 1), v[2] / (self.s[2] or 1))
        v = qrot(self.r, v)
        n = math.sqrt(sum(c * c for c in v)) or 1.0
        return (v[0] / n, v[1] / n, v[2] / n)

    def then(self, child: "Xf") -> "Xf":
        """self * child (child is in self's space)."""
        return Xf(self.point(child.p), qmul(self.r, child.r), (self.s[0] * child.s[0], self.s[1] * child.s[1], self.s[2] * child.s[2]))


def gl_p(v):
    return [-v[0], v[1], v[2]]


def gl_q(q):
    return [q[0], -q[1], -q[2], q[3]]


def v3(d):
    return (float(d["x"]), float(d["y"]), float(d["z"]))


def q4(d):
    return (float(d["x"]), float(d["y"]), float(d["z"]), float(d["w"]))


# ------------------------------------------------------------------ pack access


def default_pack() -> str:
    home = os.path.expanduser("~")
    for c in (os.path.join(home, "Desktop", "game", "obb", "footlong.base.hdog"),
              os.path.join(os.environ.get("LOCALAPPDATA", ""), "Anvil", "game", "footlong.base.hdog")):
        if os.path.isfile(c):
            return c
    return ""


def find_viewer(arg: str | None) -> str:
    """A folder holding hdogview/ (the pack reader): --viewer, next to this script, or HdogViewer's usual places."""
    here = os.path.dirname(os.path.abspath(__file__))
    home = os.path.expanduser("~")
    for c in ([arg] if arg else []) + [here, os.path.dirname(here), os.path.join(home, "Desktop", "Anvil", "HdogViewer"),
                                       os.path.join(os.environ.get("LOCALAPPDATA", ""), "Anvil", "HdogViewer")]:
        if c and os.path.isfile(os.path.join(c, "hdogview", "hdog.py")):
            return c
    raise SystemExit("Can't find the hdogview reader: it should be in the tools folder next to game_reference.py.")


class Game:
    def __init__(self, viewer: str | None, pack: str):
        sys.path.insert(0, find_viewer(viewer))
        from hdogview.catalog import Catalog
        from hdogview.hdog import HdogPack
        from hdogview.unity import PackSet

        if not pack or not os.path.isfile(pack):
            raise SystemExit(f"Can't find your game pack ({pack or 'footlong.base.hdog'}): pick footlong.base.hdog in the settings.")
        self.pack = HdogPack(pack)
        self.cat = Catalog(self.pack)
        if not self.cat.is_complete():
            # first time with this pack: index it (HdogViewer does the same, and shares the result)
            print("Indexing your game pack (first time only, a minute or two)...", flush=True)
            import time
            t0 = time.time()

            def prog(d, t, n):
                if d == t or d % 100 == 0:
                    print(f"  indexed {d}/{t} ({time.time() - t0:.0f}s)", flush=True)

            self.cat.build(None, prog)
            if not self.cat.is_complete():
                raise SystemExit("Indexing the pack didn't finish: try again.")
        self.ps = PackSet(max_loaded=64)
        self.ps.add(self.pack, self.cat)
        self.db = self.cat.db
        self.script_names: dict = {}

    def obj(self, cab, pid):
        return self.ps.get_object(cab, pid)

    def follow(self, src, pptr):
        t = self.ps.pptr_target(src, pptr["m_FileID"], pptr["m_PathID"])
        if not t:
            return None
        try:
            return self.obj(*t)
        except KeyError:  # Unity's built-in resources (default cube etc.) aren't in the pack
            return None

    def script(self, mb, tree):
        sp = tree.get("m_Script")
        if not sp:
            return ""
        key = (id(mb.assets_file), sp["m_FileID"], sp["m_PathID"])
        if key not in self.script_names:
            s = self.follow(mb, sp)
            self.script_names[key] = s.read_typetree().get("m_ClassName", "") if s else ""
        return self.script_names[key]

    def prefab_of(self, ref: str):
        row = self.db.execute("SELECT cab, path_id FROM objects WHERE ref_id=? AND script_class='ItemDef' LIMIT 1", (ref,)).fetchone()
        if not row:
            raise SystemExit(f"{ref}: no such item in the pack")
        item = self.obj(*row).read_typetree()
        pref = item["_prefab"]
        rows = self.db.execute("SELECT cab, path_id, name FROM objects WHERE container=? AND type='GameObject'", (pref["_assetGuid"],)).fetchall()
        want = pref.get("_subAssetName")
        pick = next((r for r in rows if r[2] == want), rows[0] if rows else None)
        if not pick:
            raise SystemExit(f"{ref}: its prefab isn't in the pack")
        return self.obj(pick[0], pick[1])

    def item_def(self, ref: str):
        row = self.db.execute("SELECT cab, path_id FROM objects WHERE ref_id=? AND script_class='ItemDef' LIMIT 1", (ref,)).fetchone()
        return self.obj(*row).read_typetree() if row else {}

    def prefab_named(self, key: str):
        """A prefab by "<container guid>/<root GameObject name>" (as --list-prefabs writes them)."""
        guid, _, name = key.partition("/")
        row = self.db.execute("SELECT cab, path_id FROM objects WHERE container=? AND type='GameObject' AND name=? LIMIT 1", (guid, name)).fetchone()
        if not row:
            raise SystemExit(f"{key}: no such prefab in the pack")
        return self.obj(*row)

    def pose(self, asset_obj):
        t = asset_obj.read_typetree()
        right, left = t.get("rightHandPose"), t.get("leftHandPose")
        hp = right or left
        if not hp:
            return None
        out = {
            "name": t.get("m_Name", ""),
            "pos": [gl_p(v3(p)) for p in hp.get("bonePositions", [])],
            "rot": [gl_q(q4(q)) for q in hp.get("boneRotations", [])],
        }
        if right and left and left.get("bonePositions"):
            out["left_pos"] = [gl_p(v3(p)) for p in left.get("bonePositions", [])]
            out["left_rot"] = [gl_q(q4(q)) for q in left.get("boneRotations", [])]
        return out

    def pose_by_name(self, name: str):
        row = self.db.execute("SELECT cab, path_id FROM objects WHERE script_class='HandPoseAsset' AND name=? LIMIT 1", (name,)).fetchone()
        return self.pose(self.obj(*row)) if row else None


# ------------------------------------------------------------------ prefab walk


class Walk:
    def __init__(self, g: Game):
        self.g = g
        self.meshes = []  # (name, Xf, mesh obj, [material obj])
        self.grabs = []  # (name, Xf, mainPose pptr, src obj)
        self.points = {}
        self.magwell = None
        self.mounts = []  # (name, Xf, mount type refId, rail length m)
        self.charging = None  # (Xf, travel vector in its space)
        self.bolt_travel = 0.0
        self.firearm = False

    def go(self, go_obj, parent: Xf, path: str):
        g = self.g
        t = go_obj.read_typetree()
        name = t.get("m_Name", "")
        if not t.get("m_IsActive", 1):
            return
        comps = [g.follow(go_obj, c["component"]) for c in t.get("m_Component", [])]
        comps = [c for c in comps if c is not None]
        tr = next((c for c in comps if c.type.name in ("Transform", "RectTransform")), None)
        if tr is None:
            return
        tt = tr.read_typetree()
        here = parent.then(Xf(v3(tt["m_LocalPosition"]), q4(tt["m_LocalRotation"]), v3(tt["m_LocalScale"])))
        mf = next((c for c in comps if c.type.name == "MeshFilter"), None)
        mr = next((c for c in comps if c.type.name == "MeshRenderer"), None)
        smr = next((c for c in comps if c.type.name == "SkinnedMeshRenderer"), None)
        if mf is not None and mr is not None:
            mrt = mr.read_typetree()
            if mrt.get("m_Enabled", 1):
                mesh = g.follow(mf, mf.read_typetree()["m_Mesh"])
                mats = [g.follow(mr, m) for m in mrt.get("m_Materials", [])]
                if mesh is not None:
                    self.meshes.append((name, here, mesh, mats))
        elif smr is not None:
            # skinned (hands, sosigs): the mesh as modelled (its bind pose), at the renderer
            st = smr.read_typetree()
            if st.get("m_Enabled", 1):
                mesh = g.follow(smr, st["m_Mesh"])
                mats = [g.follow(smr, m) for m in st.get("m_Materials", [])]
                if mesh is not None:
                    self.meshes.append((name, here, mesh, mats))
        for c in comps:
            if c.type.name != "MonoBehaviour":
                continue
            ct = c.read_typetree()
            cls = g.script(c, ct)
            if cls == "GrabPoint":
                self.grabs.append((name, here, ct.get("mainPose"), c, path))
            elif cls == "MagazineWell":
                self.magwell = (here, ct)
            elif cls == "FirearmStock":
                sp = ct.get("_stockPoint") or {}
                if "localPosition" in sp:
                    self.points["stock"] = here.then(Xf(v3(sp["localPosition"]), q4(sp["localRotation"])))
            elif cls == "AttachmentMount":
                for m in ct.get("mounts", [])[:1]:
                    pt = m.get("Point") or {}
                    xf = here.then(Xf(v3(pt["localPosition"]), q4(pt["localRotation"]))) if "localPosition" in pt else here
                    self.mounts.append((name, xf, (m.get("_mountType") or {}).get("_refId", ""), float(m.get("_railLength", 0.0))))
            elif cls == "CyclicBoltHandle" and self.charging is None:
                fp = ((ct.get("boltHandleTransform") or {}).get("finalPose") or {}).get("position")
                travel = v3(fp) if fp else (0.0, 0.0, 0.0)
                if not any(travel):
                    d = ct.get("cycleDirection") or {"x": 0, "y": 0, "z": -1}
                    n = float(ct.get("maxPullLength") or 0.0)
                    travel = tuple(c * n for c in v3(d))
                self.charging = (here, travel)
            elif cls in ("SelfLoadingFirearm", "Firearm") or cls.endswith("Firearm"):
                self.firearm = True
                b = (ct.get("bolts") or {}).get("singleBolt") or {}
                if b.get("cycleLength"):
                    self.bolt_travel = float(b["cycleLength"])
        low = name.lower()
        if re.fullmatch(r"_?muzzle(transform|point)?", low):
            self.points["muzzle"] = here
        elif re.fullmatch(r"_?(chamber|ejectionport|ejectport|eject)", low):
            self.points["eject" if "eject" in low else "chamber"] = here
        for ch in tt.get("m_Children", []):
            cto = g.follow(tr, ch)
            if cto is None:
                continue
            cgo = g.follow(cto, cto.read_typetree()["m_GameObject"])
            if cgo is not None:
                self.go(cgo, here, f"{path}/{name}")


# ------------------------------------------------------------------ glb writer


def texture_png(g: Game, mat_obj):
    """The material's base colour texture as PNG bytes (at most 1024 px), or None."""
    if mat_obj is None:
        return None, (1, 1, 1, 1)
    try:
        mt = mat_obj.read_typetree()
    except Exception:
        return None, (1, 1, 1, 1)
    props = mt.get("m_SavedProperties", {})
    color = (1, 1, 1, 1)
    for k, v in props.get("m_Colors", []):
        if k in ("_BaseColor", "_Color"):
            color = (v["r"], v["g"], v["b"], v["a"])
            break
    for k, v in props.get("m_TexEnvs", []):
        if k not in ("_BaseMap", "_MainTex", "_BaseColorMap", "_Albedo"):
            continue
        tex = g.follow(mat_obj, v["m_Texture"])
        if tex is None:
            continue
        try:
            img = tex.read().image
            img.thumbnail((1024, 1024))
            b = io.BytesIO()
            img.convert("RGBA").save(b, "PNG")
            return b.getvalue(), color
        except Exception:
            continue
    return None, color


def mesh_arrays(mesh_obj):
    from UnityPy.helpers.MeshHelper import MeshHandler

    m = mesh_obj.read()
    h = MeshHandler(m)
    h.process()
    verts = [tuple(v[:3]) for v in (h.m_Vertices or [])]
    norms = [tuple(n[:3]) for n in (h.m_Normals or [])]
    uvs = [tuple(u[:2]) for u in (getattr(h, "m_UV0", None) or [])]
    subs = h.get_triangles() or []
    return verts, norms, uvs, subs


def write_glb(path, walk: Walk, g: Game):
    bin_ = bytearray()
    views, accessors, meshes, nodes, materials, images, textures = [], [], [], [], [], [], []
    mat_index = {}

    def view(data: bytes, target=None):
        while len(bin_) % 4:
            bin_.append(0)
        views.append({"buffer": 0, "byteOffset": len(bin_), "byteLength": len(data), **({"target": target} if target else {})})
        bin_.extend(data)
        return len(views) - 1

    def acc(data_floats, comps, typ, minmax=False):
        raw = struct.pack(f"<{len(data_floats)}f", *data_floats)
        a = {"bufferView": view(raw, 34962), "componentType": 5126, "count": len(data_floats) // comps, "type": typ}
        if minmax:
            xs = [data_floats[i::comps] for i in range(comps)]
            a["min"] = [min(x) for x in xs]
            a["max"] = [max(x) for x in xs]
        accessors.append(a)
        return len(accessors) - 1

    def material(mobj):
        key = (id(mobj.assets_file), mobj.path_id) if mobj is not None else None
        if key in mat_index:
            return mat_index[key]
        png, color = texture_png(g, mobj)
        pbr = {"baseColorFactor": [float(c) for c in color], "metallicFactor": 0.6, "roughnessFactor": 0.5}
        if png:
            images.append({"bufferView": view(png), "mimeType": "image/png"})
            textures.append({"source": len(images) - 1})
            pbr["baseColorTexture"] = {"index": len(textures) - 1}
        materials.append({"name": getattr(mobj, "name", "") or "mat", "pbrMetallicRoughness": pbr})
        mat_index[key] = len(materials) - 1
        return mat_index[key]

    for name, xf, mesh_obj, mats in walk.meshes:
        try:
            verts, norms, uvs, subs = mesh_arrays(mesh_obj)
        except Exception as e:  # unreadable mesh: skip it
            print(f"  skip {name}: {e}", file=sys.stderr)
            continue
        if not verts or not subs:
            continue
        P = [c for v in verts for c in gl_p(xf.point(v))]
        prim_base = {"POSITION": acc(P, 3, "VEC3", True)}
        if len(norms) == len(verts):
            prim_base["NORMAL"] = acc([c for n in norms for c in gl_p(xf.dir(n))], 3, "VEC3")
        if len(uvs) == len(verts):
            prim_base["TEXCOORD_0"] = acc([c for u in uvs for c in (u[0], 1.0 - u[1])], 2, "VEC2")
        prims = []
        for si, tris in enumerate(subs):
            if not tris:
                continue
            # x was mirrored: reverse the winding
            idx = [i for t in tris for i in (t[0], t[2], t[1])]
            ib = struct.pack(f"<{len(idx)}I", *idx)
            accessors.append({"bufferView": view(ib, 34963), "componentType": 5125, "count": len(idx), "type": "SCALAR"})
            prim = {"attributes": prim_base, "indices": len(accessors) - 1}
            mobj = mats[si] if si < len(mats) else (mats[-1] if mats else None)
            prim["material"] = material(mobj)
            prims.append(prim)
        if prims:
            meshes.append({"name": name, "primitives": prims})
            nodes.append({"name": name, "mesh": len(meshes) - 1})
    while len(bin_) % 4:
        bin_.append(0)
    doc = {
        "asset": {"version": "2.0", "generator": "Anvil game_reference.py (local reference, not for distribution)"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(bin_)}],
    }
    if images:
        doc["images"] = images
        doc["textures"] = textures
    js = json.dumps(doc, separators=(",", ":")).encode()
    js += b" " * ((4 - len(js) % 4) % 4)
    out = bytearray(b"glTF") + struct.pack("<II", 2, 12 + 8 + len(js) + 8 + len(bin_))
    out += struct.pack("<I", len(js)) + b"JSON" + js + struct.pack("<I", len(bin_)) + b"BIN\x00" + bin_
    with open(path, "wb") as f:
        f.write(out)


# ------------------------------------------------------------------ main


def safe(name: str) -> str:
    return re.sub(r"[^A-Za-z0-9_.-]+", "_", name)


def pose_xf(xf: Xf):
    return {"pos": gl_p(xf.p), "rot": gl_q(xf.r)}


def export_item(g: Game, ref: str, out: str):
    name = ref.rsplit("/", 1)[-1]
    root = g.prefab_of(ref)
    w = Walk(g)
    w.go(root, Xf(), "")
    write_glb(os.path.join(out, f"{safe(name)}.glb"), w, g)
    os.makedirs(os.path.join(out, "poses"), exist_ok=True)
    grips = []
    for gname, xf, main, src, path in w.grabs:
        entry = {"name": gname, "path": path, **pose_xf(xf)}
        if main:
            po = g.follow(src, main)
            if po is not None:
                p = g.pose(po)
                if p and p["pos"]:
                    entry["pose"] = p["name"]
                    with open(os.path.join(out, "poses", f"{safe(p['name'])}.json"), "w") as f:
                        json.dump(p, f)
        grips.append(entry)
    info = {"ref": ref, "name": name, "space": "gltf", "units": "meters", "model": f"{safe(name)}.glb", "grips": grips, "points": {k: pose_xf(v) for k, v in w.points.items()}}
    info["firearm"] = w.firearm
    info["mounts"] = [{"name": n, **pose_xf(xf), "type": t, "length": ln} for n, xf, t, ln in w.mounts]
    if w.charging:
        xf, travel = w.charging
        end = xf.then(Xf(travel))
        info["charging"] = {**pose_xf(xf), "back": gl_p(end.p)}
    if w.bolt_travel:
        info["bolt_travel"] = w.bolt_travel
    try:
        it = g.item_def(ref)
        if it.get("_massGrams"):
            info["mass_kg"] = float(it["_massGrams"]) / 1000.0
        b = it.get("_bounds") or {}
        if "m_Center" in b:
            info["bounds"] = {"center": gl_p(v3(b["m_Center"])), "size": [2 * float(b["m_Extent"][k]) for k in "xyz"]}
    except Exception:
        pass
    if w.magwell:
        xf, mt = w.magwell
        info["magwell"] = {**pose_xf(xf), "dir": gl_p(xf.dir(v3(mt.get("_linearInsertionDirection", {"x": 0, "y": 1, "z": 0})))), "distance": mt.get("_linearInsertionDistance", 0.0)}
    with open(os.path.join(out, f"{safe(name)}.json"), "w") as f:
        json.dump(info, f, indent=1)
    print(f"{ref}: {len(w.meshes)} meshes, {len(grips)} grab points -> {safe(name)}.glb")


def prefab_file(key: str) -> str:
    """Cache file of a --prefab key: several prefabs share a name (OXRRightHand), so the container is in it."""
    guid, _, name = key.partition("/")
    return f"{safe(name)}_{guid[:8]}.glb"


def export_prefab(g: Game, key: str, out: str):
    w = Walk(g)
    w.go(g.prefab_named(key), Xf(), "")
    write_glb(os.path.join(out, prefab_file(key)), w, g)
    print(f"{key}: {len(w.meshes)} meshes -> {prefab_file(key)}")


HAND_RE = re.compile(r"(hand_mesh|glove.*hand|^sosig_hand$)", re.I)  # the OXR*Hand objects are bones only


def list_prefabs(g: Game, out: str):
    items = []
    guns = {r[0] for r in g.db.execute("SELECT DISTINCT ref_id FROM objects WHERE script_class='ItemDef' AND firearm=1 AND ref_id IS NOT NULL")}
    for ref, name in g.db.execute("SELECT DISTINCT ref_id, name FROM objects WHERE script_class='ItemDef' AND ref_id IS NOT NULL ORDER BY name"):
        low = (name or ref).lower()
        if ref in guns and not re.search(r"magazine|clip|round_|speedloader", low):
            group = "Guns"
        elif re.search(r"magazine|clip|speedloader|round_|cartridge|shell_", low):
            group = "Ammo"
        elif low.startswith("sosig"):
            group = "Sosig"
        elif re.search(r"scope|reflex|sight|grip|stock|suppress|muzzle|laser|light_|rail|mount|bipod|foregrip", low):
            group = "Attachments"
        else:
            group = "Items"
        items.append({"key": ref, "name": name or ref.rsplit("/", 1)[-1], "file": f"{safe(ref.rsplit('/', 1)[-1])}.glb", "group": group})
    seen = set()
    for name, guid in g.db.execute("SELECT name, container FROM objects WHERE type='GameObject' AND container IS NOT NULL"):
        if not HAND_RE.search(name or "") or (guid, name) in seen:
            continue
        seen.add((guid, name))
        key = f"{guid}/{name}"
        items.append({"key": key, "name": f"{name} ({guid[:6]})", "file": prefab_file(key), "group": "Hands"})
    with open(os.path.join(out, "prefabs.json"), "w") as f:
        json.dump(items, f)
    print(f"{len(items)} prefabs")



# ------------------------------------------------------------------ hands (skinned)

# OpenXR hand joint order, as the game's hand poses store them
XR_JOINTS = ["Palm", "Wrist",
             "ThumbMetacarpal", "ThumbProximal", "ThumbDistal", "ThumbTip",
             "IndexMetacarpal", "IndexProximal", "IndexIntermediate", "IndexDistal", "IndexTip",
             "MiddleMetacarpal", "MiddleProximal", "MiddleIntermediate", "MiddleDistal", "MiddleTip",
             "RingMetacarpal", "RingProximal", "RingIntermediate", "RingDistal", "RingTip",
             "LittleMetacarpal", "LittleProximal", "LittleIntermediate", "LittleDistal", "LittleTip"]
GLOVE_RE = re.compile(r"(hand_mesh|glove.*hand)", re.I)  # the player's hands (not sosigs')


def gl_mat(m):
    """Unity Matrix4x4 typetree (e00..e33) -> glTF space, column-major 16 floats."""
    rows = [[float(m[f"e{r}{c}"]) for c in range(4)] for r in range(4)]
    s = [-1.0, 1.0, 1.0, 1.0]
    return [rows[r][c] * s[r] * s[c] for c in range(4) for r in range(4)]


def find_smr(g: Game, go_obj):
    t = go_obj.read_typetree()
    comps = [g.follow(go_obj, c["component"]) for c in t.get("m_Component", [])]
    comps = [c for c in comps if c is not None]
    smr = next((c for c in comps if c.type.name == "SkinnedMeshRenderer"), None)
    if smr is not None:
        return smr
    tr = next((c for c in comps if c.type.name in ("Transform", "RectTransform")), None)
    for ch in (tr.read_typetree().get("m_Children", []) if tr else []):
        cto = g.follow(tr, ch)
        cgo = g.follow(cto, cto.read_typetree()["m_GameObject"]) if cto else None
        if cgo is not None:
            s = find_smr(g, cgo)
            if s is not None:
                return s
    return None


def export_hand(g: Game, key: str, out: str):
    """One glove/hand as a skinned mesh on the 26 OpenXR joints (glTF space, meters)."""
    smr = find_smr(g, g.prefab_named(key))
    if smr is None:
        raise ValueError("no skinned mesh")
    st = smr.read_typetree()
    names, rest = [], {}
    for b in st["m_Bones"]:
        tr = g.follow(smr, b)
        if tr is None:
            names.append(None)
            continue
        tt = tr.read_typetree()
        n = g.follow(tr, tt["m_GameObject"]).read_typetree()["m_Name"]
        n = n.split("_", 1)[1] if n.startswith("XRHand_") else n
        names.append(n)
        if n in XR_JOINTS:
            rest[XR_JOINTS.index(n)] = (gl_p(v3(tt["m_LocalPosition"])), gl_q(q4(tt["m_LocalRotation"])))
    if any(n not in XR_JOINTS for n in names):
        raise ValueError(f"bones aren't the OpenXR hand ({[n for n in names if n not in XR_JOINTS][:3]})")
    joint = [XR_JOINTS.index(n) for n in names]
    mesh_obj = g.follow(smr, st["m_Mesh"])
    mt = mesh_obj.read_typetree()
    from UnityPy.helpers.MeshHelper import MeshHandler
    h = MeshHandler(mesh_obj.read())
    h.process()
    verts = [tuple(v[:3]) for v in (h.m_Vertices or [])]
    norms = [tuple(n[:3]) for n in (h.m_Normals or [])]
    uvs = [tuple(u[:2]) for u in (getattr(h, "m_UV0", None) or [])]
    bw = h.m_BoneWeights or []
    bi = getattr(h, "m_BoneIndices", None) or []
    if len(bw) != len(verts) or len(bi) != len(verts):
        raise ValueError("no bone weights")
    bind = [[1.0 if r == c else 0.0 for c in range(4) for r in range(4)] for _ in range(26)]
    for k, m in enumerate(mt.get("m_BindPose", [])):
        if k < len(joint):
            bind[joint[k]] = gl_mat(m)
    tris = [i for sub in (h.get_triangles() or []) for t in sub for i in (t[0], t[2], t[1])]
    mats = [g.follow(smr, m) for m in st.get("m_Materials", [])]
    png, color = texture_png(g, mats[0] if mats else None)
    base = safe(key.rsplit("/", 1)[-1]) + "_" + key.split("/", 1)[0][:8]
    tex = None
    if png:
        tex = base + ".png"
        with open(os.path.join(out, tex), "wb") as f:
            f.write(png)
    low = key.rsplit("/", 1)[-1].lower()
    side = "left" if (low.startswith("l_") or "left" in low) else "right"
    rp = [list(rest.get(i, ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]))[0]) for i in range(26)]
    rr = [list(rest.get(i, ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]))[1]) for i in range(26)]
    r4 = lambda x: round(float(x), 5)
    doc = {
        "key": key, "name": key.rsplit("/", 1)[-1], "side": side, "space": "gltf", "units": "meters",
        "texture": tex, "color": [float(c) for c in color],
        # the rig's own local bone transforms (the palm is taken from here: poses store it differently)
        "rest_pos": rp, "rest_rot": rr,
        # per joint (OpenXR order): mesh space -> that bone's space, column-major
        "bind": bind,
        "pos": [r4(c) for v in verts for c in gl_p(v)],
        "nrm": [r4(c) for n in norms for c in gl_p(n)] if len(norms) == len(verts) else [],
        "uv": [r4(c) for u in uvs for c in (u[0], 1.0 - u[1])] if len(uvs) == len(verts) else [],
        "idx": tris,
        # 4 joints (OpenXR index) and weights per vertex
        "joints": [joint[int(j)] if int(j) < len(joint) else 1 for q in bi for j in q[:4]],
        "weights": [r4(w) for q in bw for w in q[:4]],
    }
    with open(os.path.join(out, base + ".json"), "w") as f:
        json.dump(doc, f, separators=(",", ":"))
    return {"key": key, "name": doc["name"], "side": side, "file": base + ".json"}


def export_hands(g: Game, out: str):
    d = os.path.join(out, "hands")
    os.makedirs(d, exist_ok=True)
    got, seen = [], set()
    for name, guid in g.db.execute("SELECT name, container FROM objects WHERE type='GameObject' AND container IS NOT NULL ORDER BY name"):
        if not GLOVE_RE.search(name or "") or (guid, name) in seen:
            continue
        seen.add((guid, name))
        try:
            got.append(export_hand(g, f"{guid}/{name}", d))
            print(f"hand {name}")
        except Exception as e:
            print(f"  skip hand {name}: {e}", file=sys.stderr)
    # tactical gloves first: the default look
    got.sort(key=lambda h: (0 if "tactical" in h["name"].lower() else 1, h["name"]))
    with open(os.path.join(d, "hands.json"), "w") as f:
        json.dump(got, f, indent=1)
    print(f"{len(got)} hands")


def export_all_poses(g: Game, out: str):
    d = os.path.join(out, "poses")
    os.makedirs(d, exist_ok=True)
    names = []
    for cab, pid, name in g.db.execute("SELECT cab, path_id, name FROM objects WHERE script_class='HandPoseAsset'"):
        try:
            p = g.pose(g.obj(cab, pid))
        except Exception as e:
            print(f"  skip pose {name}: {e}", file=sys.stderr)
            continue
        if not p or len(p.get("pos", [])) < 26:
            continue
        with open(os.path.join(d, f"{safe(p['name'] or name)}.json"), "w") as f:
            json.dump(p, f)
        names.append(p["name"] or name)
    print(f"{len(names)} hand poses")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--viewer", default=None, help="folder holding hdogview/ (default: next to this script)")
    ap.add_argument("--pack", default=None, help="your footlong.base.hdog")
    ap.add_argument("--out", required=True)
    ap.add_argument("--ref", action="append", default=[])
    ap.add_argument("--pose", action="append", default=[])
    ap.add_argument("--prefab", action="append", default=[])
    ap.add_argument("--list-poses", action="store_true")
    ap.add_argument("--list-prefabs", action="store_true")
    ap.add_argument("--all-poses", action="store_true")
    ap.add_argument("--hands", action="store_true")
    ap.add_argument("--setup", action="store_true", help="lists, every hand pose and the hands")
    a = ap.parse_args()
    if a.setup:
        a.list_prefabs = a.list_poses = a.all_poses = a.hands = True
    os.makedirs(a.out, exist_ok=True)
    g = Game(a.viewer, a.pack or default_pack())
    for r in a.ref:
        export_item(g, r, a.out)
    for k in a.prefab:
        export_prefab(g, k, a.out)
    if a.list_prefabs:
        list_prefabs(g, a.out)
    for n in a.pose:
        p = g.pose_by_name(n)
        if not p:
            print(f"no hand pose named {n}", file=sys.stderr)
            continue
        os.makedirs(os.path.join(a.out, "poses"), exist_ok=True)
        with open(os.path.join(a.out, "poses", f"{safe(n)}.json"), "w") as f:
            json.dump(p, f)
        print(f"pose {n}")
    if a.all_poses:
        export_all_poses(g, a.out)
    if a.list_poses:
        names = sorted(r[0] for r in g.db.execute("SELECT DISTINCT name FROM objects WHERE script_class='HandPoseAsset'"))
        with open(os.path.join(a.out, "pose_names.json"), "w") as f:
            json.dump(names, f)
        print(f"{len(names)} pose names")
    if a.hands:
        export_hands(g, a.out)


if __name__ == "__main__":
    main()

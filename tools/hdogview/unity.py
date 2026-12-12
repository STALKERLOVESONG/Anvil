"""UnityPy glue: lazy bundle loading from .hdog packs, PPtr resolution,
JSON-safe typetrees, texture and mesh extraction."""
from __future__ import annotations

import base64
import os
from collections import OrderedDict

import UnityPy
from UnityPy.environment import Environment, simplify_name
from UnityPy.files import SerializedFile

from .catalog import Catalog
from .hdog import HdogPack


class _PackEnvironment(Environment):
    """Environment that resolves CAB names to bundles inside opened packs."""

    def __init__(self, owner: "PackSet"):
        super().__init__()
        self._owner = owner

    def find_file(self, name: str, is_dependency: bool = True):
        cab = simplify_name(name)
        hit = self.get_cab(cab)
        if hit is not None:
            return hit
        if self._owner.ensure_cab(cab):
            hit = self.get_cab(cab)
            if hit is not None:
                return hit
        raise FileNotFoundError(f"{name} is not in any opened pack")


class PackSet:
    """One UnityPy environment over one or more packs (the open pack first,
    plus any sibling pack with a finished catalog, so cross-pack references
    such as preorder items pointing at base-game scripts still resolve)."""

    def __init__(self, max_loaded: int = 24):
        self.env = _PackEnvironment(self)
        self.packs: list[tuple[HdogPack, Catalog]] = []
        self.loaded: OrderedDict[tuple[str, str], list[str]] = OrderedDict()
        self.pinned: set[tuple[str, str]] = set()
        self.max_loaded = max_loaded

    def add(self, pack: HdogPack, catalog: Catalog):
        self.packs.append((pack, catalog))

    # -- loading ----------------------------------------------------------
    def _locate_cab(self, cab: str):
        for pack, cat in self.packs:
            b = cat.bundle_for_cab(cab)
            if b:
                return pack, b
        return None, None

    def ensure_cab(self, cab: str) -> bool:
        pack, bundle = self._locate_cab(cab)
        if not bundle:
            return False
        self.ensure_bundle(pack, bundle)
        return True

    def ensure_bundle(self, pack: HdogPack, bundle: str):
        key = (pack.path, bundle)
        if key in self.loaded:
            self.loaded.move_to_end(key)
            return
        before = set(self.env.cabs)
        fkey = f"{pack.stem}/{bundle}"
        self.env.load_file(pack.read_entry(bundle), name=fkey)
        self.loaded[key] = [k for k in self.env.cabs if k not in before] + [fkey]
        if pack.by_name[bundle].tag == "UABP":
            self.pinned.add(key)  # primary bundle holds the MonoScripts
        self._evict()

    def _evict(self):
        while len(self.loaded) > self.max_loaded:
            victim = next((k for k in self.loaded if k not in self.pinned), None)
            if victim is None:
                return
            keys = self.loaded.pop(victim)
            fkey = keys[-1]
            for k in keys[:-1]:
                self.env.cabs.pop(k, None)
            self.env.files.pop(fkey, None)
            self.env._container_index_built = False

    def get_object(self, cab: str, path_id: int):
        if self.env.get_cab(cab) is None and not self.ensure_cab(cab):
            raise KeyError(f"{cab} not found in any opened pack")
        sf = self.env.get_cab(cab)
        return sf.objects[path_id]

    def lookup(self, cab: str, path_id: int):
        """Catalog info for a target: (catalog, row) or (None, None)."""
        for _pack, cat in self.packs:
            r = cat.lookup(cab, path_id)
            if r:
                return cat, r
        return None, None

    def lookup_ref(self, ref_id: str):
        """Resolve an 'extref://pack/Name' RefId string to (catalog, row)."""
        for _pack, cat in self.packs:
            r = cat.lookup_ref(ref_id)
            if r:
                return cat, r
        return None, None

    def lookup_asset(self, guid: str, sub_name: str | None = None):
        """Resolve an addressable asset GUID (+ optional sub-asset name)."""
        for _pack, cat in self.packs:
            r = cat.lookup_asset(guid, sub_name)
            if r:
                return cat, r
        return None, None

    # -- pointers ---------------------------------------------------------
    @staticmethod
    def pptr_target(obj, fid: int, pid: int):
        """(cab, path_id) a PPtr inside `obj` points at, or None."""
        if not pid:
            return None
        sf: SerializedFile = obj.assets_file
        if fid == 0:
            return _cab_of(sf), pid
        if 0 < fid <= len(sf.externals):
            return simplify_name(sf.externals[fid - 1].path), pid
        return None


def _cab_of(sf) -> str:
    return simplify_name(sf.name)


def is_pptr(v) -> bool:
    return isinstance(v, dict) and len(v) == 2 and "m_FileID" in v and "m_PathID" in v


# --------------------------------------------------------------------------
# typetree -> JSON
# --------------------------------------------------------------------------

def json_safe(value, resolve=None, max_bytes_inline: int = 64):
    """Make a parsed typetree JSON-serialisable.

    bytes -> {"$bytes": n, "base64": ...} (inline only when small);
    PPtrs gain a "$ref" description when `resolve(fid, pid)` returns one.
    """
    if isinstance(value, dict):
        out = {k: json_safe(v, resolve, max_bytes_inline) for k, v in value.items()}
        if resolve and is_pptr(value):
            desc = resolve(value["m_FileID"], value["m_PathID"])
            if desc:
                out["$ref"] = desc
        return out
    if isinstance(value, (list, tuple)):
        return [json_safe(v, resolve, max_bytes_inline) for v in value]
    if isinstance(value, (bytes, bytearray, memoryview)):
        b = bytes(value)
        d = {"$bytes": len(b)}
        if len(b) <= max_bytes_inline:
            d["base64"] = base64.b64encode(b).decode()
        return d
    if isinstance(value, float) and (value != value or value in (float("inf"), float("-inf"))):
        return str(value)
    return value


# --------------------------------------------------------------------------
# textures / meshes
# --------------------------------------------------------------------------

IMAGE_TYPES = {"Texture2D", "Sprite", "Cubemap"}


def object_image(obj):
    """PIL image for Texture2D / Sprite, else None."""
    t = obj.type.name
    if t not in ("Texture2D", "Sprite"):
        return None
    data = obj.read()
    try:
        return data.image
    except Exception as first:
        if t != "Texture2D":
            raise
        img = _fallback_decode(data)
        if img is None:
            raise first
        return img


# Uncompressed formats UnityPy 1.25 trips over (e.g. RG16 -> KeyError 'raw').
# value: (numpy dtype, channels, scale-to-0..255)
_RAW_FORMATS = {
    1: ("u1", 1, 1.0),      # Alpha8
    9: ("<u2", 1, 1 / 257),  # R16
    15: ("<f2", 1, 255.0),  # RHalf
    16: ("<f2", 2, 255.0),  # RGHalf
    17: ("<f2", 4, 255.0),  # RGBAHalf
    18: ("<f4", 1, 255.0),  # RFloat
    19: ("<f4", 2, 255.0),  # RGFloat
    20: ("<f4", 4, 255.0),  # RGBAFloat
    62: ("u1", 2, 1.0),     # RG16
    63: ("u1", 1, 1.0),     # R8
}


def _fallback_decode(tex):
    import numpy as np
    from PIL import Image
    fmt = int(getattr(tex.m_TextureFormat, "value", tex.m_TextureFormat))
    spec = _RAW_FORMATS.get(fmt)
    if not spec:
        return None
    dtype, ch, scale = spec
    w, h = tex.m_Width, tex.m_Height
    raw = tex.get_image_data()
    a = np.frombuffer(raw, dtype=dtype, count=w * h * ch).astype(np.float32).reshape(h, w, ch)
    a = np.clip(a * scale, 0, 255).astype(np.uint8)
    if ch == 1:
        img = Image.fromarray(a[:, :, 0], "L")
    elif ch == 2:
        img = Image.fromarray(np.dstack([a, np.zeros((h, w, 1), np.uint8)]), "RGB")
    else:
        img = Image.fromarray(a, "RGBA")
    return img.transpose(Image.FLIP_TOP_BOTTOM)


def mesh_data(obj):
    """(vertices list[(x,y,z)], triangles list[(a,b,c)], stats dict)."""
    from UnityPy.helpers.MeshHelper import MeshHandler
    m = obj.read()
    h = MeshHandler(m)
    h.process()
    verts = [tuple(v[:3]) for v in (h.m_Vertices or [])]
    subs = h.get_triangles() or []
    tris = [t for s in subs for t in s]
    stats = {
        "name": getattr(m, "m_Name", ""),
        "vertices": len(verts),
        "triangles": len(tris),
        "submeshes": len(subs),
        "triangles_per_submesh": [len(s) for s in subs],
        "normals": bool(h.m_Normals),
        "uv0": bool(getattr(h, "m_UV0", None)),
        "uv1": bool(getattr(h, "m_UV1", None)),
        "colors": bool(getattr(h, "m_Colors", None)),
        "skinned": bool(getattr(h, "m_BoneWeights", None)),
        "bones": len(getattr(m, "m_BoneNameHashes", None) or []),
        "blend_shapes": len(getattr(getattr(m, "m_Shapes", None), "shapes", None) or []),
    }
    if verts:
        xs, ys, zs = zip(*verts)
        stats["bounds_min"] = [min(xs), min(ys), min(zs)]
        stats["bounds_max"] = [max(xs), max(ys), max(zs)]
    return verts, tris, stats


def mesh_obj_text(obj) -> str:
    return obj.read().export()


# --------------------------------------------------------------------------
# refs (IL2CPP dumps) - optional
# --------------------------------------------------------------------------

class RefsIndex:
    """Finds decompiled C# for a script class in a FootlongMods refs folder:
    refs/decompiled-cs/DiffableCs/<Assembly>/<Namespace path>/<Class>.cs."""

    def __init__(self, refs_dir: str | None):
        self.refs_dir = refs_dir
        self.cs_root = None
        self._by_name = None
        if refs_dir:
            for cand in ("decompiled-cs/DiffableCs", "decompiled-cs"):
                p = os.path.join(refs_dir, cand)
                if os.path.isdir(p):
                    self.cs_root = p
                    break

    @staticmethod
    def find_refs_near(path: str) -> str | None:
        env = os.environ.get("HDOGVIEW_REFS")
        if env and os.path.isdir(env):
            return env
        d = os.path.dirname(os.path.abspath(path))
        for _ in range(6):
            for cand in (d, os.path.join(d, "refs"), os.path.join(d, "FootlongMods", "refs")):
                if os.path.isdir(os.path.join(cand, "decompiled-cs")) or \
                        os.path.isdir(os.path.join(cand, "dummy")):
                    return cand
            nd = os.path.dirname(d)
            if nd == d:
                break
            d = nd
        return None

    def find_source(self, class_name: str, namespace: str | None, assembly: str | None):
        if not self.cs_root or not class_name:
            return None
        if assembly:
            parts = [self.cs_root, assembly] + ((namespace or "").split(".") if namespace else [])
            p = os.path.join(*parts, class_name + ".cs")
            if os.path.isfile(p):
                return p
        if self._by_name is None:
            self._by_name = {}
            for root, _dirs, files in os.walk(self.cs_root):
                for f in files:
                    if f.endswith(".cs"):
                        self._by_name.setdefault(f[:-3], []).append(os.path.join(root, f))
        hits = self._by_name.get(class_name) or []
        if namespace:
            nsp = os.sep + namespace.replace(".", os.sep) + os.sep
            for h in hits:
                if nsp in h:
                    return h
        return hits[0] if hits else None

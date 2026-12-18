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


def euler_q(e):
    """Unity Quaternion.Euler(x, y, z) (degrees; applied z, then x, then y)."""
    def axis(ax, deg):
        h = math.radians(deg) / 2
        s = math.sin(h)
        return (ax[0] * s, ax[1] * s, ax[2] * s, math.cos(h))
    qx, qy, qz = axis((1, 0, 0), e[0]), axis((0, 1, 0), e[1]), axis((0, 0, 1), e[2])
    return qmul(qy, qmul(qx, qz))


def look_q(fwd, up=(0.0, 1.0, 0.0)):
    """Unity Quaternion.LookRotation(fwd, up)."""
    def norm(v):
        n = math.sqrt(sum(c * c for c in v)) or 1.0
        return tuple(c / n for c in v)

    def cross(a, b):
        return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
    f = norm(fwd)
    r = cross(up, f)
    if sum(c * c for c in r) < 1e-10:
        r = cross((0.0, 0.0, 1.0) if abs(f[1]) > 0.9 else (0.0, 1.0, 0.0), f)
    r = norm(r)
    u = cross(f, r)
    m00, m01, m02 = r[0], u[0], f[0]
    m10, m11, m12 = r[1], u[1], f[1]
    m20, m21, m22 = r[2], u[2], f[2]
    tr = m00 + m11 + m22
    if tr > 0:
        s = math.sqrt(tr + 1.0) * 2
        return ((m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s)
    if m00 > m11 and m00 > m22:
        s = math.sqrt(1.0 + m00 - m11 - m22) * 2
        return (0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s)
    if m11 > m22:
        s = math.sqrt(1.0 + m11 - m00 - m22) * 2
        return ((m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s)
    s = math.sqrt(1.0 + m22 - m00 - m11) * 2
    return ((m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s)


def ref_id(v):
    return (v or {}).get("_refId", "") if isinstance(v, dict) else ""


# FireControlGroup.SelectorPositionType, in the game's enum order (H3VR2Lib's "fireModes" names)
FIRE_MODES = ["Safe", "Fire", "SemiAuto", "FullAuto", "Burst"]


class Walk:
    """
    One prefab, in the item root's space: the root's own transform is the origin (the game places an item by its
    root; 64 prefabs, mostly magazines and rounds, have their root saved somewhere else, which shifted them metres
    off before). Inactive objects are walked too, because the game's GetComponentsInChildren(true) counts their
    grab points and mounts and H3VR2Lib numbers them the same way; only active renderers are drawn.
    """

    def __init__(self, g: Game):
        self.g = g
        self.meshes = []  # (name, Xf, mesh obj, [material obj], path)
        self.renderers = []  # (path, name, [material obj])
        self.grabs = []  # (name, Xf, mainPose pptr, src obj, path, active)
        self.points = {}
        self.magwell = None  # (Xf, typetree, component)
        self.mounts = []  # (name, Xf, mount type refId, rail length m, shape, path)
        self.charging = None  # (Xf, travel vector in its space, transform path_id, audio refId)
        self.bolt_travel = 0.0
        self.firearm = False
        self.tr = {}  # Transform path_id -> (Xf, parent Xf, path)
        self.handles = set()  # Transform path_ids holding a CyclicBoltHandle
        self.slf = None  # (component, typetree, class): the firearm
        self.recoil = None
        self.magazine = None  # (component, typetree)
        self.attachment = None  # (component, typetree, Xf)
        self.paths = {}  # "slide" / "bolt_carrier" -> hierarchy path
        self.slide_is_handle = False
        self.fire_modes = []
        self.burst = 0
        self.sosig_wear = None  # SosigWearable typetree: what a worn piece rides on

    def go(self, go_obj, parent: Xf, path: str, active: bool = True, root: bool = True):
        g = self.g
        t = go_obj.read_typetree()
        name = t.get("m_Name", "")
        active = active and bool(t.get("m_IsActive", 1))
        comps = [g.follow(go_obj, c["component"]) for c in t.get("m_Component", [])]
        comps = [c for c in comps if c is not None]
        tr = next((c for c in comps if c.type.name in ("Transform", "RectTransform")), None)
        if tr is None:
            return
        tt = tr.read_typetree()
        local = Xf() if root else Xf(v3(tt["m_LocalPosition"]), q4(tt["m_LocalRotation"]), v3(tt["m_LocalScale"]))
        here = parent.then(local)
        rel = "" if root else (f"{path}/{name}" if path else name)
        self.tr[tr.path_id] = (here, parent, rel)
        mf = next((c for c in comps if c.type.name == "MeshFilter"), None)
        mr = next((c for c in comps if c.type.name == "MeshRenderer"), None)
        smr = next((c for c in comps if c.type.name == "SkinnedMeshRenderer"), None)
        if mf is not None and mr is not None:
            mrt = mr.read_typetree()
            if mrt.get("m_Enabled", 1) and active:
                mesh = g.follow(mf, mf.read_typetree()["m_Mesh"])
                mats = [g.follow(mr, m) for m in mrt.get("m_Materials", [])]
                if mesh is not None:
                    self.meshes.append((name, here, mesh, mats, rel))
                    self.renderers.append((rel, name, mats))
        elif smr is not None:
            # skinned (hands, sosigs): the mesh as modelled (its bind pose), at the renderer
            st = smr.read_typetree()
            if st.get("m_Enabled", 1) and active:
                mesh = g.follow(smr, st["m_Mesh"])
                mats = [g.follow(smr, m) for m in st.get("m_Materials", [])]
                if mesh is not None:
                    self.meshes.append((name, here, mesh, mats, rel))
                    self.renderers.append((rel, name, mats))
        for c in comps:
            if c.type.name != "MonoBehaviour":
                continue
            ct = c.read_typetree()
            cls = g.script(c, ct)
            if cls == "GrabPoint":
                self.grabs.append((name, here, ct.get("mainPose"), c, rel, active))
            elif cls == "MagazineWell" and self.magwell is None:
                self.magwell = (here, ct, c)
            elif cls == "FirearmStock":
                sp = ct.get("_stockPoint") or {}
                if "localPosition" in sp:
                    self.points.setdefault("stock", here.then(Xf(v3(sp["localPosition"]), q4(sp["localRotation"]))))
            elif cls == "AttachmentMount":
                # every entry is one mount in the game's list (H3VR2Lib numbers mount_N the same way)
                for m in ct.get("mounts", []):
                    pt = m.get("Point") or {}
                    xf = here.then(Xf(v3(pt["localPosition"]), q4(pt["localRotation"]))) if "localPosition" in pt else here
                    self.mounts.append((name, xf, ref_id(m.get("_mountType")), float(m.get("_railLength", 0.0)), int(m.get("_shape", 0)), rel))
            elif cls == "CyclicBoltHandle":
                self.handles.add(tr.path_id)
                if self.charging is None:
                    fp = ((ct.get("boltHandleTransform") or {}).get("finalPose") or {}).get("position")
                    travel = v3(fp) if fp else (0.0, 0.0, 0.0)
                    if not any(travel):
                        d = ct.get("cycleDirection") or {"x": 0, "y": 0, "z": -1}
                        n = float(ct.get("maxPullLength") or 0.0)
                        travel = tuple(c * n for c in v3(d))
                    self.charging = (here, travel, tr.path_id, ref_id(ct.get("audioChargingHandle")))
            elif cls == "Recoil":
                self.recoil = ct
            elif cls == "SosigWearable" and self.sosig_wear is None:
                self.sosig_wear = ct
            elif cls == "Magazine" and self.magazine is None:
                self.magazine = (c, ct)
            elif cls in ("Attachment", "BayonetAttachment", "LaserAttachment") and self.attachment is None:
                self.attachment = (c, ct, here)
            elif cls in ("SelfLoadingFirearm", "Firearm") or cls.endswith("Firearm"):
                self.firearm = True
                if self.slf is None:
                    self.slf = (c, ct, cls)
                b = (ct.get("bolts") or {}).get("singleBolt") or {}
                if b.get("cycleLength"):
                    self.bolt_travel = float(b["cycleLength"])
        low = name.lower()
        if re.fullmatch(r"_?muzzle(transform|point)?", low):
            self.points.setdefault("muzzle", here)
        elif re.fullmatch(r"_?(chamber|ejectionport|ejectport|eject)", low):
            self.points.setdefault("eject" if "eject" in low else "chamber", here)
        elif "sling" in low and "trigger" not in low:
            self.points.setdefault("sling", here)
        elif re.fullmatch(r".*(thumbsafety|safetycatch|safety)", low):
            self.points.setdefault("safety", here)
        for ch in tt.get("m_Children", []):
            cto = g.follow(tr, ch)
            if cto is None:
                continue
            cgo = g.follow(cto, cto.read_typetree()["m_GameObject"])
            if cgo is not None:
                self.go(cgo, here, rel, active, False)

    # -------------------------------------------------- after the walk: the transforms the components move

    def at(self, src, pptr):
        """(Xf, parent Xf, path) of the Transform (or GameObject) a component field points at, or None."""
        if not pptr or not isinstance(pptr, dict) or not pptr.get("m_PathID"):
            return None
        o = self.g.follow(src, pptr)
        if o is None:
            return None
        if o.type.name == "GameObject":
            for c in o.read_typetree().get("m_Component", []):
                co = self.g.follow(o, c["component"])
                if co is not None and co.type.name in ("Transform", "RectTransform"):
                    return self.tr.get(co.path_id)
            return None
        return self.tr.get(o.path_id)

    @staticmethod
    def moved(t, motion_type, end):
        """A firearm module's animated transform at its other end: motionType 0 turns (Euler degrees), 1 moves.
        Read as an offset from the rest pose: the game's parts rest at an identity local pose (G17, M4), where an
        absolute end and a relative one are the same."""
        here, parent, _ = t
        if motion_type == 0:
            return Xf(here.p, qmul(here.r, euler_q(end)), here.s)
        d = qrot(parent.r, end)
        return Xf((here.p[0] + d[0], here.p[1] + d[1], here.p[2] + d[2]), here.r, here.s)

    def finish(self):
        """Muzzle, chamber, ejection, slide / bolt travel, trigger, hammer, selector, mag catch and bolt catch from
        the firearm's own fields (the very transforms the game moves), over the name guesses."""
        if self.slf is None:
            return
        c, ct, _ = self.slf
        barrels = ct.get("barrels") or {}
        barrel = barrels.get("singleBarrel") or {}
        if barrels.get("hasMultipleBarrels") and barrels.get("multiBarrels"):
            barrel = barrels["multiBarrels"][0]
        m = self.at(c, barrel.get("muzzle"))
        if m:
            self.points["muzzle"] = m[0]
        ch = self.at(c, (barrel.get("chamber") or {}).get("transform"))
        if ch:
            self.points["chamber"] = ch[0]
        bolts = ct.get("bolts") or {}
        bolt = bolts.get("singleBolt") or {}
        if bolts.get("hasMultipleBolts") and bolts.get("multiBolts"):
            bolt = bolts["multiBolts"][0]
        # casings: from the chamber along the breech's fixed ejection direction (gun space)
        br = (bolt.get("breeches") or {}).get("singleBreech") or {}
        ed = br.get("fixedEjectionDirection")
        if "eject" not in self.points and ch and ed:
            d = v3(ed)
            if any(abs(x) > 1e-6 for x in d):
                self.points["eject"] = Xf(ch[0].p, look_q(d))
        # the slide / bolt carrier the bolt animates, and how far back it goes
        cyc = float(bolt.get("cycleLength") or 0.0)
        for key, field in (("slide", "animTransform"), ("bolt_carrier", "boltAnimTransform")):
            at = bolt.get(field) or {}
            t = self.at(c, at.get("transform"))
            if not t:
                continue
            here, parent, path = t
            fp = (at.get("finalPose") or {}).get("position")
            end = v3(fp) if fp else (0.0, 0.0, 0.0)
            if any(abs(x) > 1e-6 for x in end):
                # an absolute local pose or an offset: whichever is the cycle length away (as H3VR2Lib reads it)
                inv = (-parent.r[0], -parent.r[1], -parent.r[2], parent.r[3])
                now = qrot(inv, (here.p[0] - parent.p[0], here.p[1] - parent.p[1], here.p[2] - parent.p[2]))
                absd = math.dist(end, now)
                reld = math.sqrt(sum(x * x for x in end))
                relative = abs(reld - cyc) < abs(absd - cyc) if cyc > 0 else absd < 1e-5
                off = end if relative else tuple(end[i] - now[i] for i in range(3))
            else:
                off = (0.0, 0.0, -cyc)
            d = qrot(parent.r, off)
            self.points[f"{key}_rest"] = here
            self.points[f"{key}_back"] = Xf((here.p[0] + d[0], here.p[1] + d[1], here.p[2] + d[2]), here.r)
            self.paths[key] = path
            # a pistol's slide is its own handle; a rifle's carrier is worked by a separate charging handle
            to = self.g.follow(c, at.get("transform"))
            if key == "slide" and to is not None and to.path_id in self.handles:
                self.slide_is_handle = True
        fcg = ct.get("fireControlGroup") or {}
        for key, part in (("trigger", fcg.get("trigger") or {}), ("hammer", fcg.get("hammer") or {})):
            ts = part.get("transforms") or []
            if not ts:
                continue
            t = self.at(c, ts[0].get("transform"))
            if not t:
                continue
            self.points[f"{key}_rest"] = t[0]
            self.points[f"{key}_moved"] = self.moved(t, int(ts[0].get("motionType", 0)), v3(ts[0].get("motionEnd") or {"x": 0, "y": 0, "z": 0}))
        sels = (fcg.get("selectors") or {}).get("selectors") or []
        if sels:
            self.fire_modes = [int(x.get("type", 0)) for x in sels[0].get("selectorPositions") or []]
            self.burst = max([int(x.get("burstShots", 0)) for x in sels[0].get("selectorPositions") or []] or [0])
            st = sels[0].get("selectorTransforms") or []
            if st:
                t = self.at(c, st[0].get("transform"))
                poss = st[0].get("selectorPositions") or []
                if t and poss:
                    mt = int(st[0].get("motionType", 0))
                    self.points["selector_first"] = self.moved(t, mt, v3(poss[0]))
                    self.points["selector_last"] = self.moved(t, mt, v3(poss[-1]))
        if self.magwell:
            mc = (self.magwell[1].get("_magCatch") or {}).get("animationTransforms") or []
            if mc:
                t = self.at(self.magwell[2], mc[0].get("transform"))
                if t:
                    self.points["mag_release"] = t[0]
        bc = ct.get("boltCatches") or []
        if bc and (bc[0].get("animationTransforms") or []):
            t = self.at(c, bc[0]["animationTransforms"][0].get("transform"))
            if t:
                self.points["bolt_catch"] = t[0]

    def settings(self):
        """The base item's own numbers and sounds (what the Maker shows next to each setting)."""
        s = {}
        if self.slf is not None:
            c, ct, cls = self.slf
            s["class"] = cls
            barrels = ct.get("barrels") or {}
            barrel = barrels.get("singleBarrel") or {}
            if barrels.get("hasMultipleBarrels") and barrels.get("multiBarrels"):
                barrel = barrels["multiBarrels"][0]
            chamber = barrel.get("chamber") or {}
            bolts = ct.get("bolts") or {}
            bolt = bolts.get("singleBolt") or {}
            fcg = ct.get("fireControlGroup") or {}
            audio = {"shot": ref_id(ct.get("audio_shot")), "bolt": ref_id(bolt.get("boltAudio")), "chamber": ref_id(chamber.get("audio")),
                     "trigger": ref_id(fcg.get("triggerAudio")), "hammer": ref_id(fcg.get("hammerAudio")), "selector": ref_id(fcg.get("selectorAudio"))}
            if self.charging:
                audio["charging"] = self.charging[3]
            s["audio"] = {k: v for k, v in audio.items() if v}
            s["rounds"] = [ref_id(r) for r in chamber.get("compatibleRoundTypes") or [] if ref_id(r)]
            if barrel.get("barrelLengthMillimeter") is not None:
                s["barrelLength"] = float(barrel.get("barrelLengthMillimeter") or 0.0)
                s["inaccuracy"] = float(barrel.get("inaccuracyMOA") or 0.0)
                s["canBeSuppressed"] = bool(barrel.get("canBeSuppressed", 1))
            if bolt:
                s["cycleLength"] = float(bolt.get("cycleLength") or 0.0)
                s["boltMass"] = float(bolt.get("mass") or 0.0)
                s["spring"] = float((bolt.get("mainSpring") or {}).get("springConstant") or 0.0)
            if fcg:
                s["doubleAction"] = bool(fcg.get("isDoubleAction", 0))
                s["hammerDropTime"] = float((fcg.get("hammer") or {}).get("dropTime") or 0.0)
            if self.fire_modes:
                s["fireModes"] = [FIRE_MODES[i] if 0 <= i < len(FIRE_MODES) else str(i) for i in self.fire_modes]
                s["burstShots"] = self.burst
        if self.recoil is not None:
            s["recoil"] = float(self.recoil.get("recoilFactor") or 1.0)
        if self.magwell:
            s["magazines"] = [ref_id(r) for r in self.magwell[1].get("_compatibleContainerTypes") or [] if ref_id(r)]
        if self.magazine is not None:
            _, mt = self.magazine
            rcs = mt.get("_roundContainers") or []
            rc = rcs[0] if rcs else {}
            s["capacity"] = int(rc.get("Capacity") or 0)
            s["rounds"] = [ref_id(r) for r in rc.get("CompatibleRoundTypes") or [] if ref_id(r)]
            s["audio"] = {k: v for k, v in {"magazine": ref_id(mt.get("magazineAudio"))}.items() if v}
        if self.attachment is not None:
            _, at, here = self.attachment
            aps = []
            for ap in at.get("AttachPoints") or []:
                pt = ap.get("Point") or {}
                xf = here.then(Xf(v3(pt["localPosition"]), q4(pt["localRotation"]))) if "localPosition" in pt else here
                aps.append((xf, {"shape": int(ap.get("Shape", 0)), "mounts": [ref_id(r) for r in ap.get("CompatibleMounts") or [] if ref_id(r)]}))
            s["attach"] = [{**pose_xf(xf), **d} for xf, d in aps]
            if aps:
                self.points["attach_point"] = aps[0][0]
            s["attachmentType"] = int(at.get("_attachmentType", 0))
        return s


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

    for name, xf, mesh_obj, mats, rpath in walk.meshes:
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
            nodes.append({"name": name, "mesh": len(meshes) - 1, "extras": {"path": rpath}})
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


def texture_file(g: Game, mobj, folder: str, max_px: int = 2048):
    """The material's base colour texture saved as a PNG in the local cache (to paint a reskin over), or None.
    Read from the user's own game files for local editing only; never part of a pack."""
    if mobj is None:
        return None
    try:
        props = mobj.read_typetree().get("m_SavedProperties", {})
    except Exception:
        return None
    for k, v in props.get("m_TexEnvs", []):
        if k not in ("_BaseMap", "_MainTex", "_BaseColorMap", "_Albedo"):
            continue
        tex = g.follow(mobj, v["m_Texture"])
        if tex is None:
            continue
        try:
            tname = tex.read_typetree().get("m_Name", "")
        except Exception:
            tname = ""
        fname = safe(tname or f"tex{tex.path_id}") + ".png"
        path = os.path.join(folder, fname)
        if not os.path.isfile(path):
            try:
                img = tex.read().image
                img.thumbnail((max_px, max_px))
                os.makedirs(folder, exist_ok=True)
                img.convert("RGBA").save(path, "PNG")
            except Exception:
                continue
        return fname
    return None


def material_name(m):
    if m is None:
        return ""
    try:
        return m.read_typetree().get("m_Name", "")
    except Exception:
        return ""


def export_item(g: Game, ref: str, out: str, textures: bool = True):
    name = ref.rsplit("/", 1)[-1]
    root = g.prefab_of(ref)
    w = Walk(g)
    w.go(root, Xf(), "")
    w.finish()
    settings = w.settings()
    write_glb(os.path.join(out, f"{safe(name)}.glb"), w, g)
    os.makedirs(os.path.join(out, "poses"), exist_ok=True)
    grips = []
    for gname, xf, main, src, path, active in w.grabs:
        entry = {"name": gname, "path": path, **pose_xf(xf)}
        if not active:
            entry["active"] = False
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
    info["format"] = 2  # root-relative; points from the components' own transforms
    info["firearm"] = w.firearm
    info["mounts"] = [{"name": n, **pose_xf(xf), "type": t, "length": ln, "shape": sh, "path": pa} for n, xf, t, ln, sh, pa in w.mounts]
    if w.charging:
        xf, travel = w.charging[0], w.charging[1]
        end = xf.then(Xf(travel))
        info["charging"] = {**pose_xf(xf), "back": gl_p(end.p)}
    if w.bolt_travel:
        info["bolt_travel"] = w.bolt_travel
    info["slide_is_handle"] = w.slide_is_handle
    info["paths"] = w.paths
    info["settings"] = settings
    # the parts a reskin paints: each drawn renderer (its path under the item root) and its material slots
    tex_dir = f"{safe(name)}_tex"
    rends = []
    for path, rname, mats in w.renderers:
        slots = []
        for m in mats:
            t = texture_file(g, m, os.path.join(out, tex_dir)) if textures else None
            slots.append({"material": material_name(m), "texture": f"{tex_dir}/{t}" if t else None})
        rends.append({"path": path, "name": rname, "slots": slots})
    info["renderers"] = rends
    try:
        it = g.item_def(ref)
        if it.get("_massGrams"):
            info["mass_kg"] = float(it["_massGrams"]) / 1000.0
        b = it.get("_bounds") or {}
        if "m_Center" in b:
            info["bounds"] = {"center": gl_p(v3(b["m_Center"])), "size": [2 * float(b["m_Extent"][k]) for k in "xyz"]}
    except Exception:
        pass
    wear = wearable_info(g, ref, w)
    info["wear_read"] = True  # set when the extractor knows about wearables (absent: an older cache file)
    if wear:
        info["wearable"] = wear
    if w.magwell:
        xf, mt = w.magwell[0], w.magwell[1]
        info["magwell"] = {**pose_xf(xf), "dir": gl_p(xf.dir(v3(mt.get("_linearInsertionDirection", {"x": 0, "y": 1, "z": 0})))), "distance": mt.get("_linearInsertionDistance", 0.0)}
    with open(os.path.join(out, f"{safe(name)}.json"), "w") as f:
        json.dump(info, f, indent=1)
    return info


WEAR_SLOTS = ["head", "face", "chest", "belt", "backpack", "ears", "gloves", "outfit"]  # ItemWearableDef.Slot
WEAR_MODES = ["invisible", "this", "other"]  # ItemWearableDef.WearMode


def wearable_info(g: Game, ref: str, w: "Walk"):
    """A wearable's slot, how the game wears it and the sosig link it rides on (from its ItemWearableDef and the
    prefab's SosigWearable), or None for anything that isn't worn."""
    row = g.db.execute("SELECT cab, path_id FROM objects WHERE ref_id=? AND script_class='ItemDef' LIMIT 1", (ref,)).fetchone()
    if not row:
        return None
    o = g.obj(*row)
    for p in o.read_typetree().get("_propertiesList", []) or []:
        po = g.follow(o, p)
        if po is None:
            continue
        pt = po.read_typetree()
        if "wearMode" not in pt or "slot" not in pt:
            continue
        slot, mode = int(pt["slot"]), int(pt["wearMode"])
        out = {"slot": WEAR_SLOTS[slot] if 0 <= slot < len(WEAR_SLOTS) else str(slot),
               "mode": WEAR_MODES[mode] if 0 <= mode < len(WEAR_MODES) else str(mode)}
        sw = w.sosig_wear or {}
        ha = sw.get("hardAttaches") or []
        if ha:
            link = int(ha[0].get("link", -1))
            out["link"] = BODY_LINKS[link] if 0 <= link < len(BODY_LINKS) else str(link)
        elif sw.get("skinners"):
            out["link"] = "skinned"
        return out
    return None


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

# the game's asset lists the Maker's settings pick from (ids only: names, never the assets)
DEF_CLASSES = {
    "shot": "AudioProfileGunShot", "bolt": "AudioProfileGunReceiver", "magazine": "AudioProfileMagazine",
    "chamber": "AudioProfileChamber", "trigger": "AudioProfileGunTrigger", "hammer": "AudioProfileGunHammer",
    "selector": "AudioProfileGunSelector", "charging": "AudioProfileChargingHandle", "magRelease": "AudioProfileMagRelease",
    "attachment": "AudioProfileAttachment", "rounds": "RoundTypeDef", "containers": "RoundContainerTypeDef",
    "mounts": "MountTypeDef",
}


# The sosig links in SosigBody.links order (the game's SosigWearable.HardAttach.Link: what worn pieces ride on)
BODY_LINKS = ["legs_lower", "legs_upper", "torso", "head"]


def export_body(g: Game, out: str):
    """The player's body as the hub mirror and other players see it (the game's standard sosig) for the Wearable
    Maker: sosig_body.glb (the body mesh at rest, root at the feet) and sosig_body.json (where each link is, the
    origin a hat, glasses or a backpack is worn at)."""
    row = g.db.execute("SELECT cab, path_id FROM objects WHERE script_class='SosigBody' AND go_name='Sosig' LIMIT 1").fetchone()
    if not row:
        row = g.db.execute("SELECT cab, path_id FROM objects WHERE script_class='SosigBody' LIMIT 1").fetchone()
    if not row:
        raise SystemExit("No sosig body in the pack")
    sb = g.obj(*row)
    st = sb.read_typetree()
    go = g.follow(sb, st["m_GameObject"])
    w = Walk(g)
    w.go(go, Xf(), "")
    links = {}
    for i, p in enumerate(st.get("links", []) or []):
        mb = g.follow(sb, p)
        if mb is None or i >= len(BODY_LINKS):
            continue
        at = w.at(mb, mb.read_typetree().get("m_GameObject"))
        if at:
            links[BODY_LINKS[i]] = pose_xf(at[0])
    # just the body: no blob shadow or status icons
    w.meshes = [m for m in w.meshes if "shadow" not in m[0].lower()]
    write_glb(os.path.join(out, "sosig_body.glb"), w, g)
    with open(os.path.join(out, "sosig_body.json"), "w") as f:
        json.dump({"space": "gltf", "units": "meters", "model": "sosig_body.glb", "links": links}, f, indent=1)
    print(f"sosig body: {len(w.meshes)} meshes, links {', '.join(links)}")


def list_defs(g: Game, out: str):
    defs = {}
    for key, cls in DEF_CLASSES.items():
        rows = g.db.execute("SELECT DISTINCT ref_id FROM objects WHERE script_class=? AND ref_id IS NOT NULL ORDER BY name", (cls,))
        defs[key] = [r[0] for r in rows]
    with open(os.path.join(out, "defs.json"), "w") as f:
        json.dump(defs, f, indent=1)
    print("defs: " + ", ".join(f"{k} {len(v)}" for k, v in defs.items()))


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
    ap.add_argument("--list-defs", action="store_true")
    ap.add_argument("--all-poses", action="store_true")
    ap.add_argument("--hands", action="store_true")
    ap.add_argument("--body", action="store_true", help="the sosig body worn pieces sit on (Wearable Maker)")
    ap.add_argument("--setup", action="store_true", help="lists, every hand pose and the hands")
    a = ap.parse_args()
    if a.setup:
        a.list_prefabs = a.list_poses = a.all_poses = a.hands = a.body = True
    os.makedirs(a.out, exist_ok=True)
    g = Game(a.viewer, a.pack or default_pack())
    for r in a.ref:
        info = export_item(g, r, a.out)
        print(f"{r}: {len(info['grips'])} grab points, {len(info['points'])} points, {len(info['mounts'])} mounts -> {info['model']}")
    for k in a.prefab:
        export_prefab(g, k, a.out)
    if a.list_prefabs:
        list_prefabs(g, a.out)
        list_defs(g, a.out)
    for n in a.pose:
        p = g.pose_by_name(n)
        if not p:
            print(f"no hand pose named {n}", file=sys.stderr)
            continue
        os.makedirs(os.path.join(a.out, "poses"), exist_ok=True)
        with open(os.path.join(a.out, "poses", f"{safe(n)}.json"), "w") as f:
            json.dump(p, f)
        print(f"pose {n}")
    if a.list_defs and not a.list_prefabs:
        list_defs(g, a.out)
    if a.all_poses:
        export_all_poses(g, a.out)
    if a.list_poses:
        names = sorted(r[0] for r in g.db.execute("SELECT DISTINCT name FROM objects WHERE script_class='HandPoseAsset'"))
        with open(os.path.join(a.out, "pose_names.json"), "w") as f:
            json.dump(names, f)
        print(f"{len(names)} pose names")
    if a.hands:
        export_hands(g, a.out)
    if a.body:
        export_body(g, a.out)


if __name__ == "__main__":
    main()

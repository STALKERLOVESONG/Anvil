"""Object catalog for an .hdog pack, cached in SQLite.

Scanning every bundle is the slow part (a few minutes for the 2.7 GB base
pack), so the result goes into a per-pack cache folder and is reused on the
next open. The scan is resumable: each bundle is committed when it finishes,
and a re-open only scans bundles that are missing.

CLI:  python -m hdogview.catalog <pack.hdog> [--jobs N]
"""
from __future__ import annotations

import argparse
import os
import re
import sqlite3
import sys
import time
import traceback
from concurrent.futures import ProcessPoolExecutor, as_completed

from .hdog import HdogPack

SCHEMA_VERSION = 4  # bump when the scanned columns change

# Firearm quick filter. A keyword counts at a word or camelCase boundary, so
# "AmmoBox", "ak74_magazine", "ItemFirearmDef" match but "Ground" and
# "Background" do not.
FIREARM_WORDS = ["Firearm", "Gun", "Weapon", "Magazine", "Mag", "Ammo", "Cartridge", "Round"]


def _build_firearm_re():
    alts = []
    for w in FIREARM_WORDS:
        lw, cw, uw = w.lower(), w[0].upper() + w[1:].lower(), w.upper()
        # Words must end at a boundary only for short ones that are prefixes
        # of unrelated words (Mag -> Magic, Gun -> Gunk is fine either way).
        tail = r"(?![a-z])" if w == "Mag" else ""
        alts.append(rf"(?<![A-Za-z])(?:{lw}|{cw}|{uw}){tail}")
        alts.append(rf"(?<=[a-z0-9]){cw}{tail}")
    return re.compile("|".join(alts))


FIREARM_RE = _build_firearm_re()


def is_firearm_text(*texts) -> bool:
    return any(t and FIREARM_RE.search(t) for t in texts)


def cache_root() -> str:
    base = os.environ.get("HDOGVIEW_CACHE") or os.path.join(
        os.environ.get("LOCALAPPDATA") or os.path.expanduser("~/.cache"), "HdogViewer", "cache")
    os.makedirs(base, exist_ok=True)
    return base


def cache_dir_for(pack: HdogPack) -> str:
    d = os.path.join(cache_root(), f"{pack.stem}_{pack.file_size}_{pack.mtime_ns}")
    os.makedirs(d, exist_ok=True)
    return d


# --------------------------------------------------------------------------
# Worker side (runs in child processes)
# --------------------------------------------------------------------------

def _simplify(name: str) -> str:
    from UnityPy.environment import simplify_name
    return simplify_name(name)


def scan_entry(pack_path: str, name: str, offset: int, size: int) -> dict:
    """Scan one bundle. Returns plain data only (picklable)."""
    import UnityPy
    from UnityPy.files import SerializedFile

    out = {"name": name, "cabs": [], "objects": [], "scripts": [], "owns": [], "error": None}
    try:
        with open(pack_path, "rb") as f:
            f.seek(offset)
            data = f.read(size)
        env = UnityPy.load(data)
        for cab_key, sf in list(env.cabs.items()):
            if not isinstance(sf, SerializedFile):
                continue
            cab = _simplify(cab_key)
            out["cabs"].append(cab)
            ext = [_simplify(x.path) for x in sf.externals]

            def ext_cab(fid):
                if fid == 0:
                    return cab
                if 0 < fid <= len(ext):
                    return ext[fid - 1]
                return None

            containers = {}
            for obj in sf.objects.values():
                if obj.type.name == "AssetBundle":
                    try:
                        ab = obj.parse_as_dict()
                        for path, info in ab.get("m_Container", []):
                            a = info.get("asset", {})
                            if a.get("m_FileID") == 0:
                                containers.setdefault(a.get("m_PathID"), path)
                    except Exception:
                        pass

            for pid, obj in sf.objects.items():
                tname = obj.type.name
                name_ = None
                go_pid = None
                s_cab = s_pid = None
                ref_id = None
                try:
                    if tname == "MonoBehaviour":
                        head = obj.read_typetree(
                            nodes=_mb_head_node(obj), wrap=False, check_read=False)
                        name_ = head.get("m_Name")
                        g = head.get("m_GameObject") or {}
                        if g.get("m_FileID") == 0 and g.get("m_PathID"):
                            go_pid = g["m_PathID"]
                        s = head.get("m_Script") or {}
                        if s.get("m_PathID"):
                            s_cab = ext_cab(s.get("m_FileID", 0))
                            s_pid = s["m_PathID"]
                        if go_pid is None and name_:
                            # A named ScriptableObject (e.g. ItemDef). Record its
                            # RefId and the nameless sub-objects it points at
                            # (ItemFirearmDef etc. in _propertiesList).
                            full = obj.parse_as_dict()
                            r = full.get("RefId")
                            if isinstance(r, dict) and isinstance(r.get("_refId"), str):
                                ref_id = r["_refId"]
                            for child in _local_pptrs(full):
                                if child != pid:
                                    out["owns"].append((cab, child, pid))
                    elif tname == "MonoScript":
                        d = obj.parse_as_dict()
                        name_ = d.get("m_ClassName") or d.get("m_Name")
                        out["scripts"].append((cab, pid, d.get("m_ClassName"),
                                               d.get("m_Namespace"), d.get("m_AssemblyName")))
                    else:
                        node = obj._get_typetree_node()
                        kids = node.m_Children or []
                        if kids and kids[0].m_Name == "m_GameObject":
                            obj.reset()
                            fid = obj.reader.read_int()
                            gp = obj.reader.read_long()
                            if fid == 0 and gp:
                                go_pid = gp
                        else:
                            name_ = obj.peek_name()
                except Exception:
                    pass
                out["objects"].append((cab, pid, int(obj.class_id), tname, name_, go_pid,
                                       s_cab, s_pid, containers.get(pid), obj.byte_size, ref_id))
    except Exception:
        out["error"] = traceback.format_exc(limit=3)
    return out


def _local_pptrs(value, depth=0):
    """Yield path ids of same-file PPtrs (m_FileID 0) anywhere in a typetree dict."""
    if depth > 12:
        return
    if isinstance(value, dict):
        if len(value) == 2 and "m_FileID" in value and "m_PathID" in value:
            if value["m_FileID"] == 0 and value["m_PathID"]:
                yield value["m_PathID"]
            return
        for v in value.values():
            yield from _local_pptrs(v, depth + 1)
    elif isinstance(value, list):
        for v in value:
            if isinstance(v, (dict, list)):
                yield from _local_pptrs(v, depth + 1)


def _mb_head_node(obj):
    """Typetree node cut after m_Name: m_GameObject, m_Enabled, m_Script, m_Name."""
    node = obj._get_typetree_node()
    peek = node.get_name_peek_node()
    return peek[0] if peek else node


# --------------------------------------------------------------------------
# Main-process side
# --------------------------------------------------------------------------

class Catalog:
    def __init__(self, pack: HdogPack):
        self.pack = pack
        self.dir = cache_dir_for(pack)
        self.path = os.path.join(self.dir, "catalog.sqlite")
        self.db = sqlite3.connect(self.path, check_same_thread=False)
        self.db.create_function("fa", 1, lambda s: 1 if s and FIREARM_RE.search(s) else 0,
                                deterministic=True)
        self._init_schema()

    def _init_schema(self):
        c = self.db
        c.execute("CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT)")
        row = c.execute("SELECT v FROM meta WHERE k='schema'").fetchone()
        if row and int(row[0]) != SCHEMA_VERSION:
            for t in ("bundles", "cabs", "objects", "scripts", "owns"):
                c.execute(f"DROP TABLE IF EXISTS {t}")
            c.execute("DELETE FROM meta")
        c.executescript("""
        CREATE TABLE IF NOT EXISTS bundles(
            id INTEGER PRIMARY KEY, name TEXT UNIQUE, display TEXT, tag TEXT,
            offset INTEGER, size INTEGER, n_objects INTEGER, error TEXT, firearm INTEGER DEFAULT 0);
        CREATE TABLE IF NOT EXISTS cabs(cab TEXT PRIMARY KEY, bundle_id INTEGER);
        CREATE TABLE IF NOT EXISTS objects(
            id INTEGER PRIMARY KEY, bundle_id INTEGER, cab TEXT, path_id INTEGER,
            class_id INTEGER, type TEXT, name TEXT, go_path_id INTEGER,
            script_cab TEXT, script_path_id INTEGER, container TEXT, byte_size INTEGER,
            script_class TEXT, script_ns TEXT, script_asm TEXT, go_name TEXT,
            label TEXT, firearm INTEGER DEFAULT 0, ref_id TEXT, owner_path_id INTEGER);
        CREATE TABLE IF NOT EXISTS owns(cab TEXT, child INTEGER, owner INTEGER,
            PRIMARY KEY(cab, child));
        CREATE TABLE IF NOT EXISTS scripts(
            cab TEXT, path_id INTEGER, class_name TEXT, namespace TEXT, assembly TEXT,
            PRIMARY KEY(cab, path_id));
        CREATE INDEX IF NOT EXISTS ix_obj_bundle ON objects(bundle_id);
        CREATE INDEX IF NOT EXISTS ix_obj_cabpid ON objects(cab, path_id);
        """)
        c.execute("INSERT OR REPLACE INTO meta VALUES('schema', ?)", (str(SCHEMA_VERSION),))
        c.execute("INSERT OR REPLACE INTO meta VALUES('pack', ?)", (self.pack.path,))
        c.commit()

    # -- build ------------------------------------------------------------
    def missing_entries(self):
        done = {r[0] for r in self.db.execute("SELECT name FROM bundles WHERE n_objects IS NOT NULL")}
        return [e for e in self.pack.bundle_entries() if e.name not in done]

    def is_complete(self) -> bool:
        r = self.db.execute("SELECT v FROM meta WHERE k='finalized'").fetchone()
        return bool(r) and not self.missing_entries()

    def build(self, jobs: int | None = None, progress=None, cancel=None):
        """Scan missing bundles in parallel. progress(done, total, name)."""
        todo = sorted(self.missing_entries(), key=lambda e: -e.size)
        total = len(todo)
        if total:
            self.db.execute("DELETE FROM meta WHERE k='finalized'")
            self.db.commit()
        jobs = jobs or max(1, (os.cpu_count() or 2) - 1)
        done = 0
        if total:
            with ProcessPoolExecutor(max_workers=jobs) as ex:
                futs = {ex.submit(scan_entry, self.pack.path, e.name, e.offset, e.size): e
                        for e in todo}
                try:
                    for fut in as_completed(futs):
                        e = futs[fut]
                        try:
                            res = fut.result()
                        except Exception as exc:  # worker crashed
                            res = {"name": e.name, "cabs": [], "objects": [], "scripts": [],
                                   "owns": [], "error": repr(exc)}
                        self._store(e, res)
                        done += 1
                        if progress:
                            progress(done, total, self.pack.display_name(e))
                        if cancel and cancel():
                            for f in futs:
                                f.cancel()
                            ex.shutdown(wait=False, cancel_futures=True)
                            return False
                except KeyboardInterrupt:
                    ex.shutdown(wait=False, cancel_futures=True)
                    raise
        self.finalize()
        return True

    def _store(self, e, res):
        c = self.db
        c.execute("DELETE FROM objects WHERE bundle_id=?", (e.index,))
        c.execute("INSERT OR REPLACE INTO bundles(id,name,display,tag,offset,size,n_objects,error)"
                  " VALUES(?,?,?,?,?,?,?,?)",
                  (e.index, e.name, self.pack.display_name(e), e.tag, e.offset, e.size,
                   len(res["objects"]), res["error"]))
        for cab in res["cabs"]:
            c.execute("INSERT OR REPLACE INTO cabs VALUES(?,?)", (cab, e.index))
        c.executemany(
            "INSERT INTO objects(bundle_id,cab,path_id,class_id,type,name,go_path_id,"
            "script_cab,script_path_id,container,byte_size,ref_id) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            [(e.index,) + tuple(o) for o in res["objects"]])
        c.executemany("INSERT OR REPLACE INTO scripts VALUES(?,?,?,?,?)", res["scripts"])
        c.executemany("INSERT OR IGNORE INTO owns VALUES(?,?,?)", res.get("owns", []))
        c.commit()

    def finalize(self):
        """Resolve script classes and GameObject names; compute firearm flags."""
        c = self.db
        c.executescript("""
        CREATE INDEX IF NOT EXISTS ix_obj_cabgo ON objects(cab, go_path_id);
        CREATE INDEX IF NOT EXISTS ix_obj_type ON objects(type);
        CREATE INDEX IF NOT EXISTS ix_obj_script ON objects(script_class);
        UPDATE objects SET script_class=s.class_name, script_ns=s.namespace, script_asm=s.assembly
          FROM scripts s WHERE objects.script_cab=s.cab AND objects.script_path_id=s.path_id;
        DROP TABLE IF EXISTS temp.gonames;
        CREATE TEMP TABLE gonames(cab TEXT, path_id INTEGER, name TEXT, PRIMARY KEY(cab, path_id));
        INSERT OR IGNORE INTO gonames SELECT cab, path_id, name FROM objects WHERE type='GameObject';
        UPDATE objects SET go_name=g.name FROM gonames g
          WHERE objects.go_path_id IS NOT NULL AND g.cab=objects.cab AND g.path_id=objects.go_path_id;
        UPDATE objects SET label = COALESCE(NULLIF(name,''), go_name, '');
        UPDATE objects SET owner_path_id = w.owner FROM owns w
          WHERE objects.label = '' AND objects.go_path_id IS NULL
            AND w.cab = objects.cab AND w.child = objects.path_id;
        UPDATE objects SET label = o.label || ' › ' || COALESCE(objects.script_class, objects.type)
          FROM objects o WHERE objects.owner_path_id IS NOT NULL
            AND o.cab = objects.cab AND o.path_id = objects.owner_path_id AND o.label != '';
        DROP TABLE IF EXISTS temp.fa_text;
        CREATE TEMP TABLE fa_text(t TEXT PRIMARY KEY, f INTEGER);
        INSERT OR IGNORE INTO fa_text SELECT DISTINCT label, 0 FROM objects WHERE label IS NOT NULL;
        INSERT OR IGNORE INTO fa_text SELECT DISTINCT script_class, 0 FROM objects WHERE script_class IS NOT NULL;
        INSERT OR IGNORE INTO fa_text SELECT DISTINCT go_name, 0 FROM objects WHERE go_name IS NOT NULL;
        UPDATE fa_text SET f = fa(t);
        DELETE FROM fa_text WHERE f = 0;
        UPDATE objects SET firearm = (
            (label IS NOT NULL AND label IN (SELECT t FROM fa_text))
            OR (script_class IS NOT NULL AND script_class IN (SELECT t FROM fa_text))
            OR (go_name IS NOT NULL AND go_name IN (SELECT t FROM fa_text)));
        DROP TABLE IF EXISTS temp.fa_go;
        CREATE TEMP TABLE fa_go(cab TEXT, path_id INTEGER, PRIMARY KEY(cab, path_id));
        INSERT OR IGNORE INTO fa_go SELECT cab, go_path_id FROM objects
          WHERE type='MonoBehaviour' AND go_path_id IS NOT NULL
            AND script_class IN (SELECT t FROM fa_text);
        UPDATE objects SET firearm = 1 FROM fa_go f
          WHERE objects.type='GameObject' AND objects.cab=f.cab AND objects.path_id=f.path_id;
        UPDATE objects SET firearm = 1 WHERE firearm = 0 AND id IN (
          SELECT o.id FROM objects c JOIN objects o ON o.cab = c.cab AND o.path_id = c.owner_path_id
          WHERE c.firearm = 1 AND c.owner_path_id IS NOT NULL);
        CREATE INDEX IF NOT EXISTS ix_obj_ref ON objects(ref_id);
        CREATE INDEX IF NOT EXISTS ix_obj_container ON objects(container);
        UPDATE bundles SET firearm = (fa(name) OR id IN (SELECT DISTINCT bundle_id FROM objects WHERE firearm=1));
        """)
        c.execute("INSERT OR REPLACE INTO meta VALUES('finalized','1')")
        c.commit()

    # -- queries ----------------------------------------------------------
    def bundle_for_cab(self, cab: str):
        r = self.db.execute("SELECT b.name FROM cabs c JOIN bundles b ON b.id=c.bundle_id "
                            "WHERE c.cab=?", (cab,)).fetchone()
        return r[0] if r else None

    def lookup(self, cab: str, path_id: int):
        return self.db.execute(
            "SELECT o.id, o.type, o.label, o.script_class, b.display FROM objects o "
            "JOIN bundles b ON b.id=o.bundle_id WHERE o.cab=? AND o.path_id=?",
            (cab, path_id)).fetchone()

    def lookup_ref(self, ref_id: str):
        return self.db.execute(
            "SELECT o.id, o.type, o.label, o.script_class, b.display FROM objects o "
            "JOIN bundles b ON b.id=o.bundle_id WHERE o.ref_id=? LIMIT 1", (ref_id,)).fetchone()

    def lookup_asset(self, guid: str, sub_name: str | None = None):
        rows = self.db.execute(
            "SELECT o.id, o.type, o.label, o.script_class, b.display FROM objects o "
            "JOIN bundles b ON b.id=o.bundle_id WHERE o.container=?", (guid,)).fetchall()
        if sub_name:
            for r in rows:
                if r[2] == sub_name:
                    return r
        return rows[0] if rows else None

    def object_row(self, oid: int):
        cur = self.db.execute(
            "SELECT o.*, b.name AS bundle, b.display AS bundle_display FROM objects o "
            "JOIN bundles b ON b.id=o.bundle_id WHERE o.id=?", (oid,))
        r = cur.fetchone()
        return dict(zip([d[0] for d in cur.description], r)) if r else None

    def stats(self):
        q = self.db.execute
        return {
            "bundles": q("SELECT COUNT(*) FROM bundles").fetchone()[0],
            "objects": q("SELECT COUNT(*) FROM objects").fetchone()[0],
            "errors": q("SELECT COUNT(*) FROM bundles WHERE error IS NOT NULL").fetchone()[0],
            "firearm": q("SELECT COUNT(*) FROM objects WHERE firearm=1").fetchone()[0],
        }


def main(argv=None):
    ap = argparse.ArgumentParser(description="Build the object catalog for an .hdog pack")
    ap.add_argument("pack")
    ap.add_argument("--jobs", type=int, default=None)
    ap.add_argument("--limit", type=int, default=None, help="scan only N bundles (testing)")
    a = ap.parse_args(argv)
    pack = HdogPack(a.pack)
    cat = Catalog(pack)
    print("cache:", cat.dir)
    t0 = time.time()
    if a.limit:
        keep = {e.name for e in sorted(cat.missing_entries(), key=lambda e: e.size)[:a.limit]}
        keep.add(next(e.name for e in pack.entries if e.tag == "UABP"))
        cat.missing_entries = lambda: [e for e in pack.bundle_entries() if e.name in keep
                                       and not cat.db.execute("SELECT 1 FROM bundles WHERE name=? AND n_objects IS NOT NULL", (e.name,)).fetchone()]

    def prog(d, t, n):
        if d == t or d % 25 == 0:
            print(f"  {d}/{t}  {time.time() - t0:6.1f}s  {n}", flush=True)

    cat.build(a.jobs, prog)
    print("done in %.1fs" % (time.time() - t0), cat.stats())


if __name__ == "__main__":
    sys.exit(main())

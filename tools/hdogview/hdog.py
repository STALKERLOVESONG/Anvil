"""Reader for Footlong ``.hdog`` content packs.

Layout (worked out from footlong.base.hdog / footlong.preorder_meta.hdog):

    0x00  "HDOG\\0"                         5-byte magic
    0x05  gzip member                      UTF-8 (BOM) JSON manifest:
                                           ModuleNamespace, FileIndex,
                                           AssetToBundleMap {guid: bundle},
                                           BundleDependencyMap {bundle: [deps]},
                                           RefIdRemaps
    ....  entry blobs, back to back        raw UnityFS AssetBundles (LZ4 blocks)
                                           and FMOD .bank files (RIFF)
    toff  index trailer, `count` records:
              u32 offset, u32 size, u8 name_len, name, 4-byte ASCII tag
    EOF-8 u32 count, u32 toff

Tags seen: INFO (the gzip manifest), UABP (primary bundle: MonoScripts and
shared definitions), UABR (regular bundle), FMBK (FMOD sound bank).

The file is only ever opened read-only and read by seeking, never loaded whole.
"""
from __future__ import annotations

import gzip
import io
import json
import os
import struct
from dataclasses import dataclass

MAGIC = b"HDOG\x00"

TAG_LABELS = {
    "INFO": "Manifest",
    "UABP": "Primary bundle",
    "UABR": "Bundle",
    "FMBK": "FMOD bank",
}


class HdogError(Exception):
    pass


@dataclass(frozen=True)
class Entry:
    index: int
    name: str
    tag: str
    offset: int
    size: int

    @property
    def is_bundle(self) -> bool:
        return self.tag in ("UABP", "UABR")


class HdogPack:
    def __init__(self, path: str):
        self.path = os.path.abspath(path)
        st = os.stat(self.path)
        self.file_size = st.st_size
        self.mtime_ns = st.st_mtime_ns
        with open(self.path, "rb") as f:
            if f.read(5) != MAGIC:
                raise HdogError("not an HDOG pack (bad magic)")
            if self.file_size < 16:
                raise HdogError("file too short")
            f.seek(-8, os.SEEK_END)
            count, toff = struct.unpack("<II", f.read(8))
            if not (0 < toff < self.file_size - 8):
                raise HdogError(
                    "index trailer offset out of range - file may be truncated "
                    "(still being copied?)")
            f.seek(toff)
            trailer = f.read(self.file_size - 8 - toff)
        self.entries: list[Entry] = []
        o = 0
        try:
            for i in range(count):
                off, size, ln = struct.unpack_from("<IIB", trailer, o)
                o += 9
                name = trailer[o:o + ln].decode("utf-8")
                o += ln
                tag = trailer[o:o + 4].decode("ascii")
                o += 4
                self.entries.append(Entry(i, name, tag, off, size))
        except (struct.error, UnicodeDecodeError) as e:
            raise HdogError(f"corrupt index trailer: {e}") from e
        for e in self.entries:
            if e.offset + e.size > toff:
                raise HdogError(f"entry {e.name} runs past the index - truncated file?")
        self.by_name = {e.name: e for e in self.entries}
        self._manifest = None

    @property
    def stem(self) -> str:
        return os.path.splitext(os.path.basename(self.path))[0]

    def read_entry(self, entry: Entry | str) -> bytes:
        if isinstance(entry, str):
            entry = self.by_name[entry]
        with open(self.path, "rb") as f:
            f.seek(entry.offset)
            data = f.read(entry.size)
        if len(data) != entry.size:
            raise HdogError(f"short read for {entry.name}")
        return data

    def copy_entry_to(self, entry: Entry | str, out_path: str, chunk: int = 1 << 22):
        """Stream one entry to a file without holding it in memory."""
        if isinstance(entry, str):
            entry = self.by_name[entry]
        with open(self.path, "rb") as src, open(out_path, "wb") as dst:
            src.seek(entry.offset)
            left = entry.size
            while left:
                buf = src.read(min(chunk, left))
                if not buf:
                    raise HdogError("unexpected EOF")
                dst.write(buf)
                left -= len(buf)

    @property
    def manifest(self) -> dict:
        if self._manifest is None:
            info = next((e for e in self.entries if e.tag == "INFO"), None)
            if info is None:
                self._manifest = {}
            else:
                raw = gzip.GzipFile(fileobj=io.BytesIO(self.read_entry(info))).read()
                self._manifest = json.loads(raw.decode("utf-8-sig"))
        return self._manifest

    def bundle_entries(self) -> list[Entry]:
        return [e for e in self.entries if e.is_bundle]

    def display_name(self, entry: Entry) -> str:
        """Strip the module namespace prefix: footlong.base_AK74 -> AK74."""
        ns = self.manifest.get("ModuleNamespace") or self.stem
        n = entry.name
        if n.startswith(ns + "_"):
            return n[len(ns) + 1:]
        return n


def check_expected_size(path: str, expected: int | None) -> str | None:
    """Return a warning string if the file is shorter than expected."""
    if expected is None:
        return None
    actual = os.path.getsize(path)
    if actual < expected:
        return f"{os.path.basename(path)} is {actual:,} bytes, expected {expected:,} (still copying?)"
    return None

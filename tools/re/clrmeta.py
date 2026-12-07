"""Minimal ECMA-335 metadata reader: types, fields, field marshal, class layout.

Usage: python3 -I clrmeta.py <assembly.dll> <TypeName> [...]
Prints the native layout of each named value type (recursing into nested
value types), using FieldMarshal ByValArray/ByValTStr sizes and ClassLayout.
"""
import struct
import sys

TABLE_NAMES = {
    0x00: "Module", 0x01: "TypeRef", 0x02: "TypeDef", 0x03: "FieldPtr", 0x04: "Field",
    0x05: "MethodPtr", 0x06: "MethodDef", 0x07: "ParamPtr", 0x08: "Param",
    0x09: "InterfaceImpl", 0x0A: "MemberRef", 0x0B: "Constant", 0x0C: "CustomAttribute",
    0x0D: "FieldMarshal", 0x0E: "DeclSecurity", 0x0F: "ClassLayout", 0x10: "FieldLayout",
    0x11: "StandAloneSig", 0x12: "EventMap", 0x13: "EventPtr", 0x14: "Event",
    0x15: "PropertyMap", 0x16: "PropertyPtr", 0x17: "Property", 0x18: "MethodSemantics",
    0x19: "MethodImpl", 0x1A: "ModuleRef", 0x1B: "TypeSpec", 0x1C: "ImplMap",
    0x1D: "FieldRVA", 0x1E: "EncLog", 0x1F: "EncMap", 0x20: "Assembly",
    0x21: "AssemblyProcessor", 0x22: "AssemblyOS", 0x23: "AssemblyRef",
    0x24: "AssemblyRefProcessor", 0x25: "AssemblyRefOS", 0x26: "File",
    0x27: "ExportedType", 0x28: "ManifestResource", 0x29: "NestedClass",
    0x2A: "GenericParam", 0x2B: "MethodSpec", 0x2C: "GenericParamConstraint",
}

CODED = {
    "TypeDefOrRef": (2, ["TypeDef", "TypeRef", "TypeSpec"]),
    "HasConstant": (2, ["Field", "Param", "Property"]),
    "HasCustomAttribute": (5, ["MethodDef", "Field", "TypeRef", "TypeDef", "Param",
                               "InterfaceImpl", "MemberRef", "Module", "DeclSecurity",
                               "Property", "Event", "StandAloneSig", "ModuleRef",
                               "TypeSpec", "Assembly", "AssemblyRef", "File",
                               "ExportedType", "ManifestResource", "GenericParam",
                               "GenericParamConstraint", "MethodSpec"]),
    "HasFieldMarshal": (1, ["Field", "Param"]),
    "HasDeclSecurity": (2, ["TypeDef", "MethodDef", "Assembly"]),
    "MemberRefParent": (3, ["TypeDef", "TypeRef", "ModuleRef", "MethodDef", "TypeSpec"]),
    "HasSemantics": (1, ["Event", "Property"]),
    "MethodDefOrRef": (1, ["MethodDef", "MemberRef"]),
    "MemberForwarded": (1, ["Field", "MethodDef"]),
    "Implementation": (2, ["File", "AssemblyRef", "ExportedType"]),
    "CustomAttributeType": (3, ["Unused0", "Unused1", "MethodDef", "MemberRef", "Unused4"]),
    "ResolutionScope": (2, ["Module", "ModuleRef", "AssemblyRef", "TypeRef"]),
    "TypeOrMethodDef": (1, ["TypeDef", "MethodDef"]),
}

# Column schema: s=string heap, g=guid heap, b=blob heap, 1/2/4 fixed,
# T:<table> simple index, C:<coded> coded index.
SCHEMA = {
    "Module": ["2", "s", "g", "g", "g"],
    "TypeRef": ["C:ResolutionScope", "s", "s"],
    "TypeDef": ["4", "s", "s", "C:TypeDefOrRef", "T:Field", "T:MethodDef"],
    "FieldPtr": ["T:Field"],
    "Field": ["2", "s", "b"],
    "MethodPtr": ["T:MethodDef"],
    "MethodDef": ["4", "2", "2", "s", "b", "T:Param"],
    "ParamPtr": ["T:Param"],
    "Param": ["2", "2", "s"],
    "InterfaceImpl": ["T:TypeDef", "C:TypeDefOrRef"],
    "MemberRef": ["C:MemberRefParent", "s", "b"],
    "Constant": ["2", "C:HasConstant", "b"],
    "CustomAttribute": ["C:HasCustomAttribute", "C:CustomAttributeType", "b"],
    "FieldMarshal": ["C:HasFieldMarshal", "b"],
    "DeclSecurity": ["2", "C:HasDeclSecurity", "b"],
    "ClassLayout": ["2", "4", "T:TypeDef"],
    "FieldLayout": ["4", "T:Field"],
    "StandAloneSig": ["b"],
    "EventMap": ["T:TypeDef", "T:Event"],
    "EventPtr": ["T:Event"],
    "Event": ["2", "s", "C:TypeDefOrRef"],
    "PropertyMap": ["T:TypeDef", "T:Property"],
    "PropertyPtr": ["T:Property"],
    "Property": ["2", "s", "b"],
    "MethodSemantics": ["2", "T:MethodDef", "C:HasSemantics"],
    "MethodImpl": ["T:TypeDef", "C:MethodDefOrRef", "C:MethodDefOrRef"],
    "ModuleRef": ["s"],
    "TypeSpec": ["b"],
    "ImplMap": ["2", "C:MemberForwarded", "s", "T:ModuleRef"],
    "FieldRVA": ["4", "T:Field"],
    "EncLog": ["4", "4"],
    "EncMap": ["4"],
    "Assembly": ["4", "2", "2", "2", "2", "4", "b", "s", "s"],
    "AssemblyProcessor": ["4"],
    "AssemblyOS": ["4", "4", "4"],
    "AssemblyRef": ["2", "2", "2", "2", "4", "b", "s", "s", "b"],
    "AssemblyRefProcessor": ["4", "T:AssemblyRef"],
    "AssemblyRefOS": ["4", "4", "4", "T:AssemblyRef"],
    "File": ["4", "s", "b"],
    "ExportedType": ["4", "4", "s", "s", "C:Implementation"],
    "ManifestResource": ["4", "4", "s", "C:Implementation"],
    "NestedClass": ["T:TypeDef", "T:TypeDef"],
    "GenericParam": ["2", "2", "C:TypeOrMethodDef", "s"],
    "MethodSpec": ["C:MethodDefOrRef", "b"],
    "GenericParamConstraint": ["T:GenericParam", "C:TypeDefOrRef"],
}


class Meta:
    def __init__(self, path):
        self.d = open(path, "rb").read()
        self._parse_pe()
        self._parse_tables()

    def _rva(self, rva):
        for va, vs, raw, rs in self.sections:
            if va <= rva < va + max(vs, rs):
                return rva - va + raw
        raise ValueError(hex(rva))

    def _parse_pe(self):
        d = self.d
        pe = struct.unpack_from("<I", d, 0x3C)[0]
        nsec = struct.unpack_from("<H", d, pe + 6)[0]
        optsz = struct.unpack_from("<H", d, pe + 20)[0]
        opt = pe + 24
        magic = struct.unpack_from("<H", d, opt)[0]
        dd = opt + (96 if magic == 0x10B else 112)
        cli_rva = struct.unpack_from("<I", d, dd + 14 * 8)[0]
        sec = opt + optsz
        self.sections = []
        for i in range(nsec):
            o = sec + i * 40
            vs, va, rs, raw = struct.unpack_from("<IIII", d, o + 8)
            self.sections.append((va, vs, raw, rs))
        cli = self._rva(cli_rva)
        md_rva = struct.unpack_from("<I", d, cli + 8)[0]
        self.md = self._rva(md_rva)
        o = self.md + 12
        vlen = struct.unpack_from("<I", d, o)[0]
        o += 4 + vlen + 2
        n = struct.unpack_from("<H", d, o)[0]
        o += 2
        self.streams = {}
        for _ in range(n):
            off, size = struct.unpack_from("<II", d, o)
            o += 8
            e = d.index(b"\0", o)
            name = d[o:e].decode()
            o = (e + 4) & ~3
            self.streams[name] = (self.md + off, size)

    def _parse_tables(self):
        d = self.d
        t = self.streams.get("#~") or self.streams["#-"]
        o = t[0]
        heap = d[o + 6]
        valid = struct.unpack_from("<Q", d, o + 8)[0]
        o += 24
        self.rows = {}
        for i in range(64):
            if valid >> i & 1:
                self.rows[TABLE_NAMES[i]] = struct.unpack_from("<I", d, o)[0]
                o += 4
        if heap & 0x20:  # extra data (EnC)
            o += 4
        sz = {"s": 4 if heap & 1 else 2, "g": 4 if heap & 2 else 2, "b": 4 if heap & 4 else 2}

        def colsize(c):
            if c in sz:
                return sz[c]
            if c in ("1", "2", "4"):
                return int(c)
            kind, name = c.split(":")
            if kind == "T":
                return 2 if self.rows.get(name, 0) < 0x10000 else 4
            bits, tabs = CODED[name]
            m = max(self.rows.get(x, 0) for x in tabs)
            return 2 if m < (1 << (16 - bits)) else 4

        self.tables = {}
        for i in range(64):
            name = TABLE_NAMES.get(i)
            if name not in self.rows:
                continue
            cols = SCHEMA[name]
            sizes = [colsize(c) for c in cols]
            rows = []
            for _ in range(self.rows[name]):
                r = []
                for s in sizes:
                    r.append(struct.unpack_from({2: "<H", 4: "<I"}[s], d, o)[0])
                    o += s
                rows.append(r)
            self.tables[name] = rows

    def string(self, idx):
        o = self.streams["#Strings"][0] + idx
        return self.d[o:self.d.index(b"\0", o)].decode()

    def blob(self, idx):
        o = self.streams["#Blob"][0] + idx
        n, o = self._cint(o)
        return self.d[o:o + n]

    def _cint(self, o):
        b = self.d[o]
        if b & 0x80 == 0:
            return b, o + 1
        if b & 0xC0 == 0x80:
            return ((b & 0x3F) << 8) | self.d[o + 1], o + 2
        return ((b & 0x1F) << 24) | (self.d[o + 1] << 16) | (self.d[o + 2] << 8) | self.d[o + 3], o + 4


def cint(b, i):
    x = b[i]
    if x & 0x80 == 0:
        return x, i + 1
    if x & 0xC0 == 0x80:
        return ((x & 0x3F) << 8) | b[i + 1], i + 2
    return ((x & 0x1F) << 24) | (b[i + 1] << 16) | (b[i + 2] << 8) | b[i + 3], i + 4


PRIM = {0x02: ("bool", 1), 0x03: ("char", 2), 0x04: ("i8", 1), 0x05: ("u8", 1),
        0x06: ("i16", 2), 0x07: ("u16", 2), 0x08: ("i32", 4), 0x09: ("u32", 4),
        0x0A: ("i64", 8), 0x0B: ("u64", 8), 0x0C: ("f32", 4), 0x0D: ("f64", 8),
        0x18: ("isize", 4), 0x19: ("usize", 4), 0x0E: ("string", None)}


class Model:
    def __init__(self, m):
        self.m = m
        td = m.tables["TypeDef"]
        self.types = []
        nested = {r[0]: r[1] for r in m.tables.get("NestedClass", [])}
        for i, r in enumerate(td, 1):
            ns, name = m.string(r[2]), m.string(r[1])
            self.types.append({"idx": i, "flags": r[0], "name": name, "ns": ns,
                               "fields": r[4], "enclosing": nested.get(i)})
        for i, t in enumerate(self.types):
            end = self.types[i + 1]["fields"] if i + 1 < len(self.types) else len(m.tables["Field"]) + 1
            t["field_range"] = range(t["fields"], end)
        self.marshal = {}
        for r in m.tables.get("FieldMarshal", []):
            tag, idx = r[0] & 1, r[0] >> 1
            if tag == 0:
                self.marshal[idx] = m.blob(r[1])
        self.layout = {r[2]: (r[0], r[1]) for r in m.tables.get("ClassLayout", [])}
        self.flayout = {r[1]: r[0] for r in m.tables.get("FieldLayout", [])}

    def full(self, t):
        if t["enclosing"]:
            return self.full(self.types[t["enclosing"] - 1]) + "/" + t["name"]
        return (t["ns"] + "." if t["ns"] else "") + t["name"]

    def find(self, name):
        return [t for t in self.types if self.full(t) == name or self.full(t).endswith("/" + name)
                or (t["name"] == name)]

    def typeref_name(self, coded):
        tag, idx = coded & 3, coded >> 2
        if tag == 0:
            return ("def", self.types[idx - 1])
        if tag == 1:
            r = self.m.tables["TypeRef"][idx - 1]
            return ("ref", self.m.string(r[2]) + "." + self.m.string(r[1]))
        return ("spec", idx)

    def field_sig(self, blob):
        assert blob[0] == 0x06
        i = 1
        while blob[i] in (0x1F, 0x20):
            _, i = cint(blob, i + 1)
        return self._type(blob, i)[0]

    def _type(self, b, i):
        e = b[i]
        i += 1
        if e in PRIM:
            return ("prim", e), i
        if e in (0x11, 0x12):
            c, i = cint(b, i)
            return ("vt" if e == 0x11 else "class", self.typeref_name(c)), i
        if e == 0x1D:
            inner, i = self._type(b, i)
            return ("szarray", inner), i
        if e == 0x1C:
            return ("object",), i
        return ("unknown", e), i


def native_size(model, ty, marshal, seen=()):
    """Return (size, align, description)."""
    if ty[0] == "prim":
        e = ty[1]
        name, sz = PRIM[e]
        if marshal:
            nt = marshal[0]
            if nt == 0x17:  # ByValTStr
                n, _ = cint(marshal, 1)
                return n, 1, f"char[{n}] (ByValTStr)"
            if e == 0x02 and nt in (0x02, 0x04, 0x05):  # bool as I1/U1
                return 1, 1, "bool(1)"
        if e == 0x02:
            return 4, 4, "BOOL(4)"
        if e == 0x03:
            return 1, 1, "char(ansi)"
        return sz, sz, name
    if ty[0] == "vt":
        kind, t = ty[1]
        if kind != "def":
            return {"System.Byte": (1, 1), "System.UInt16": (2, 2)}.get(t, (None, 1)) + (t,)
        sz, al = struct_layout(model, t, seen, quiet=True)
        return sz, al, model.full(t)
    if ty[0] == "szarray":
        if not marshal or marshal[0] != 0x1E:
            return None, 1, "array without ByValArray"
        n, j = cint(marshal, 1)
        esz, eal, edesc = native_size(model, ty[1], None, seen)
        if esz is None:
            return None, eal, f"{edesc}[{n}]"
        return esz * n, eal, f"{edesc}[{n}]"
    return None, 1, str(ty)


def struct_layout(model, t, seen=(), quiet=False, out=None):
    if t["idx"] in seen:
        raise RecursionError(model.full(t))
    seen = seen + (t["idx"],)
    m = model.m
    pack, cls_size = model.layout.get(t["idx"], (0, 0))
    pack = pack or 8
    off = 0
    maxal = 1
    explicit = (t["flags"] & 0x18) == 0x10
    rows = []
    for fi in t["field_range"]:
        fr = m.tables["Field"][fi - 1]
        if fr[0] & 0x10:  # static
            continue
        name = m.string(fr[1])
        ty = model.field_sig(m.blob(fr[2]))
        sz, al, desc = native_size(model, ty, model.marshal.get(fi), seen)
        al = min(al, pack)
        if explicit:
            off = model.flayout.get(fi, 0)
        else:
            off = (off + al - 1) // al * al
        rows.append((off, sz, name, desc))
        maxal = max(maxal, al)
        if not explicit:
            off += sz or 0
        else:
            off = max(off, off + (sz or 0))
    size = (off + maxal - 1) // maxal * maxal
    if explicit:
        size = max((o + (s or 0) for o, s, _, _ in rows), default=0)
    if cls_size:
        size = cls_size
    if out is not None:
        out.append((model.full(t), size, pack, rows))
    return size, maxal


def main():
    m = Meta(sys.argv[1])
    model = Model(m)
    done = set()
    queue = []
    for name in sys.argv[2:]:
        queue += model.find(name)
    while queue:
        t = queue.pop(0)
        if t["idx"] in done:
            continue
        done.add(t["idx"])
        out = []
        size, al = struct_layout(model, t, out=out)
        full, size, pack, rows = out[0]
        print(f"\n== {full}  size={size} pack={pack}")
        for off, sz, name, desc in rows:
            print(f"  +{off:#06x} {str(sz):>5}  {name:<28} {desc}")
        for fi in t["field_range"]:
            fr = m.tables["Field"][fi - 1]
            if fr[0] & 0x10:
                continue
            ty = model.field_sig(m.blob(fr[2]))
            while ty[0] == "szarray":
                ty = ty[1]
            if ty[0] == "vt" and ty[1][0] == "def":
                queue.append(ty[1][1])


if __name__ == "__main__":
    main()

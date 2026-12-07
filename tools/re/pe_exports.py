"""List exports of a 32-bit PE DLL whose names contain any of the given words.

Usage: python3 -I pe_exports.py <file.dll> <word> [...]
Prints the virtual address (image base + RVA) and the name of each match.
"""
import struct
import sys


def main():
    d = open(sys.argv[1], "rb").read()
    pe = struct.unpack_from("<I", d, 0x3C)[0]
    nsec = struct.unpack_from("<H", d, pe + 6)[0]
    optsz = struct.unpack_from("<H", d, pe + 20)[0]
    opt = pe + 24
    base = struct.unpack_from("<I", d, opt + 28)[0]
    exp_rva = struct.unpack_from("<I", d, opt + 96)[0]
    secs = []
    for i in range(nsec):
        vs, va, _, raw = struct.unpack_from("<IIII", d, opt + optsz + i * 40 + 8)
        secs.append((va, vs, raw))

    def off(rva):
        for va, vs, raw in secs:
            if va <= rva < va + vs:
                return rva - va + raw
        raise ValueError(hex(rva))

    e = off(exp_rva)
    _, _, nn, af, anames, aords = struct.unpack_from("<IIIIII", d, e + 16)
    for i in range(nn):
        o = off(struct.unpack_from("<I", d, off(anames) + 4 * i)[0])
        name = d[o:d.index(b"\0", o)].decode()
        ordinal = struct.unpack_from("<H", d, off(aords) + 2 * i)[0]
        rva = struct.unpack_from("<I", d, off(af) + 4 * ordinal)[0]
        if any(w in name for w in sys.argv[2:]):
            print(hex(base + rva), name)


if __name__ == "__main__":
    main()

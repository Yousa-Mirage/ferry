"""Pack the files in directory `from`, less cases.json, into the archive `to`.

The archive holds no owners and a fixed time, so that packing the same files
gives the same archive.

Usage: python3 pack.py <from> <to>
"""

import os
import sys
import tarfile

source, dest = sys.argv[1:]


def anonymous(info):
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    info.mode = 0o644
    info.mtime = 1577836800  # 2020-01-01
    return info


names = sorted(set(os.listdir(source)) - {"cases.json"})
with tarfile.open(dest, "w:xz", format=tarfile.USTAR_FORMAT, preset=9) as tar:
    for name in names:
        tar.add(os.path.join(source, name), name, filter=anonymous)
print(len(names), "files")

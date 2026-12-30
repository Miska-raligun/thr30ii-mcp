"""Check the exact formats consumed by packaging/delta.py on deterministic fixtures."""
import io
from pathlib import Path
import random
import runpy
import struct
import tarfile
import tempfile
import zipfile
import zlib

publisher = runpy.run_path('packaging/delta.py')
image, digest = publisher['image'], publisher['digest']

def unpack(old, patch):
    data = zlib.decompress(patch)
    assert data[:4] == b'THR1'
    pos = 4
    out = bytearray()
    while pos < len(data):
        op, = struct.unpack_from('<I', data, pos)
        pos += 4
        if op >> 31:
            at, = struct.unpack_from('<I', data, pos)
            pos += 4
            out += old[at:at+(op & 0x7fffffff)]
        else:
            out += data[pos:pos+op]
            pos += op
    return bytes(out)

def fixture(path, data):
    path.mkdir()
    (path/'thr30ii-windows-x64.exe').write_bytes(data)
    with tarfile.open(path/'thr30ii-linux-x64.tar.gz','w:gz') as t:
        info = tarfile.TarInfo('thr30ii')
        info.size = len(data)
        t.addfile(info,io.BytesIO(data))
    with zipfile.ZipFile(path/'thr30ii-macos-arm64.zip','w') as z:
        for f in publisher['FILES']:
            z.writestr('THR30II.app/Contents/'+f, data if f == 'MacOS/thr30ii' else f.encode())

with tempfile.TemporaryDirectory() as tmp:
    old, new = Path(tmp)/'old', Path(tmp)/'new'
    seed = random.Random(42)
    base = seed.randbytes(524288)
    fixture(old,base)
    fixture(new,base[:4096]+seed.randbytes(32000)+base[30000:])
    publisher['publish'](new,old)
    for target in ['windows-x64','linux-x64','macos-arm64']:
        source, expected = image(old,target), image(new,target)
        for tag in ('full',digest(source)):
            patch = (new/f'update-{target}-{tag}-{digest(expected)}.thr').read_bytes()
            assert unpack(source if tag != 'full' else b'',patch) == expected

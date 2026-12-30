"""Produce bounded COPY/literal streams from release archives, without running them."""
import hashlib
import pathlib
import struct
import sys
import tarfile
import zipfile
import zlib

FILES = ['MacOS/thr30ii', 'Info.plist', 'Resources/icon.icns', '_CodeSignature/CodeResources']
LIMIT = 96 * 1024 * 1024

def image(folder, target):
    name = folder / ('thr30ii-' + target)
    if target == 'windows-x64':
        return name.with_suffix('.exe').read_bytes()
    if target == 'linux-x64':
        with tarfile.open(name.with_suffix('.tar.gz')) as archive:
            return archive.extractfile('thr30ii').read(LIMIT + 1)
    with zipfile.ZipFile(name.with_suffix('.zip')) as archive:
        chunks = [archive.read('THR30II.app/Contents/' + f) for f in FILES]
        return b''.join(struct.pack('<I', len(chunk)) + chunk for chunk in chunks)

def digest(data):
    return hashlib.sha256(data).hexdigest()

def encode(old, new):
    # Sliding search tolerates shifted sections. Confirm a complete block before COPY.
    if not 0 < len(new) <= LIMIT or len(old) > LIMIT:
        raise ValueError('unexpected image size')
    block = 256
    out = bytearray(b'THR1')
    def literal(chunk):
        if chunk:
            out.extend(struct.pack('<I',len(chunk)))
            out.extend(chunk)
    if not old:
        literal(new)
    else:
        index = {old[i:i+16]:i for i in range(0,len(old)-block+1,block)}
        i = start = 0
        while i + block <= len(new):
            j = index.get(new[i:i+16])
            if j is None or old[j:j+block] != new[i:i+block]:
                i += 1
                continue
            literal(new[start:i])
            n = block
            while i+n+block <= len(new) and old[j+n:j+n+block] == new[i+n:i+n+block]:
                n += block
            out.extend(struct.pack('<II',n | 0x80000000,j))
            i += n
            start = i
        literal(new[start:])
    return zlib.compress(out, 9)

def publish(folder, previous):
    for target in ['windows-x64','linux-x64','macos-arm64']:
        try:
                new = image(folder,target)
        except FileNotFoundError:
            continue
        prefix = 'update-' + target + '-'
        suffix = '-' + digest(new) + '.thr'
        full = encode(b'',new)
        (folder / (prefix + 'full' + suffix)).write_bytes(full)
        try:
            old = image(previous,target)
        except (FileNotFoundError, KeyError):
            continue
        patch = encode(old,new)
        print(target, 'full',len(full),'delta',len(patch))
        if len(patch) < len(full):
            (folder / (prefix + digest(old) + suffix)).write_bytes(patch)

if __name__ == '__main__':
    publish(*map(pathlib.Path,sys.argv[1:]))

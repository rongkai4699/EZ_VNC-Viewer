"""Hash-checked vcpkg download adapter for this build environment."""
import hashlib
import pathlib
import sys
import urllib.request

url, expected, destination = sys.argv[1:]
if not url.startswith('https://') or len(expected) != 128:
    raise ValueError('Expected an HTTPS asset with a SHA512 digest')
target = pathlib.Path(destination)
digest = hashlib.sha512()
request = urllib.request.Request(url, headers={'User-Agent': 'VNC-Suite-Build'})
try:
    with urllib.request.urlopen(request, timeout=60) as source, target.open('wb') as output:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
            output.write(chunk)
    if digest.hexdigest().lower() != expected.lower():
        raise ValueError('Asset SHA512 mismatch')
except Exception:
    target.unlink(missing_ok=True)
    raise

"""Start the Windows release's matching Linux helper without installing files."""
import hashlib
import os
import sys

arch, size, digest, protocol = sys.argv[1:]
if os.uname().machine != arch or not hasattr(os, "memfd_create") or os.execve not in os.supports_fd:
    sys.exit(1)
remaining = int(size)
if not 0 < remaining <= 64 * 1024 * 1024:
    sys.exit(1)

fd = os.memfd_create("repository-agent")
sys.stdout.buffer.write(b"GC1\n")
sys.stdout.buffer.flush()
check = hashlib.sha256()
with os.fdopen(fd, "wb", closefd=False) as image:
    while remaining:
        block = os.read(0, min(remaining, 256 * 1024))
        if not block:
            sys.exit(1)
        check.update(block)
        image.write(block)
        remaining -= len(block)
if check.hexdigest() != digest:
    sys.exit(1)
os.execve(fd, ["repository-agent", protocol], os.environ)

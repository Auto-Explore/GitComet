"""Exercise the shipped WSL bootstrap on Linux and verify the release handoff."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile

SMOKE = json.loads(Path("crates/gitcomet-core/src/agent/protocol/smoke.json").read_text())
PROTOCOL = SMOKE["protocol"]
LOADER = Path("crates/gitcomet-core/src/agent/launch.py")


def frame(value):
    data = json.dumps(value).encode()
    return struct.pack("<I", len(data)) + data


def take(data):
    size, = struct.unpack_from("<I", data)
    return json.loads(data[4:4+size]), data[4+size:]


def smoke(image, manifest):
    args = ["/usr/bin/python3", "-I", "-S", "-B", "-c", LOADER.read_text(),
            manifest["machine"], str(len(image)), manifest["sha256"], PROTOCOL]
    for broken in (image[:-1], image[:-1] + bytes([image[-1] ^ 1])):
        result = subprocess.run(args, input=broken, capture_output=True, timeout=15)
        if result.returncode == 0 or result.stdout != b"GC1\n":
            raise RuntimeError("loader failed to reject damaged image after readiness")
    with tempfile.TemporaryDirectory() as repo, tempfile.TemporaryDirectory() as home:
        subprocess.run(["git", "init", "-q", repo], check=True)
        request = frame({"root": repo, "mode": "Read"})
        request += bytes(SMOKE["empty_stats_request"])
        result = subprocess.run(args, input=image + request, stdout=subprocess.PIPE,
                                env=dict(os.environ, HOME=home, TMPDIR=home, XDG_STATE_HOME=home),
                                check=True, timeout=30)
        if any(Path(home).iterdir()):
            raise RuntimeError("agent left state in the Linux home or temporary directory")
        if not result.stdout.startswith(b"GC1\n"):
            raise RuntimeError("wrong loader revision")
        hello, data = take(result.stdout[4:])
        ready, tail = take(data)
        if (hello["protocol"] != PROTOCOL or hello["build"] != manifest["build"]
                or hello["arch"] != manifest["machine"]
                or not {"watch", "blame", "stats"}.issubset(hello["capabilities"])
                or ready is not True or tail != bytes(SMOKE["empty_stats_reply"])):
            raise RuntimeError("unexpected agent handshake or response")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["pack", "verify"])
    parser.add_argument("directory", type=Path)
    parser.add_argument("arch", choices=["arm64", "x86_64"])
    parser.add_argument("build")
    parser.add_argument("--exe", type=Path)
    args = parser.parse_args()
    image = (args.directory / "agent").read_bytes()
    target = args.directory / "manifest.json"
    manifest = dict(machine="aarch64" if args.arch == "arm64" else "x86_64",
                    build=args.build, protocol=PROTOCOL, loader=1,
                    length=len(image), sha256=hashlib.sha256(image).hexdigest())
    if args.action == "pack":
        smoke(image, manifest)
        target.write_text(json.dumps(manifest, indent=2) + "\n")
    elif json.loads(target.read_text()) != manifest:
        raise RuntimeError("agent image, target or release revision mismatch")
    if args.exe and image not in args.exe.read_bytes():
        raise RuntimeError("Windows executable does not contain the verified agent")


if __name__ == "__main__":
    main()

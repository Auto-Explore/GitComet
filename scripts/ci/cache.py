#!/usr/bin/env python3
"""Bounded dependency caches. Never cache credentials or test results; of this repository's code, only PINNED_SOURCES."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tarfile
import time
import tomllib
from urllib.parse import urlsplit
from urllib.request import url2pathname

from run import CONTEXTS

ROOT = Path(__file__).resolve().parents[2]
REPORTS = Path(os.environ.get("GITCOMET_CI_REPORT_DIR", ROOT / "target/ci-reports"))
ARCHIVE_VERSION = 3
PREFIX = f"gitcomet-ci-v{ARCHIVE_VERSION}-"
MIB = 1024**2
MANIFEST_LIMIT = 4096
# Path packages cached like external ones: the vendored dependencies and the font assets one of them embeds.
# Cargo judges a path package by its files' modification times, and a checkout resets those. Their times are
# pinned instead, and a bundle's units for them are reused only while pinned_digest() matches the bundle's.
# The helper before pinning reads the same archive: it restores these units and Cargo rebuilds them.
PINNED_SOURCES = ("vendor", "crates/gitcomet-fonts")
PINNED_MTIME = 946684800  # 2000-01-01, older than any build output


SOURCE_FAMILIES = {"linux", "darwin", "windows"}


def source_family():
    """The host's name in the source cache key and in [sources_mib]."""
    return platform.system().lower()


def load_budgets(path):
    budgets = tomllib.loads(path.read_text(encoding="utf-8"))
    if set(budgets) != {"allowance_bytes", "sources_mib", "compiled_mib"}:
        raise ValueError(f"{path.name} must define exactly allowance_bytes, [sources_mib] and [compiled_mib]")
    if not isinstance(budgets["sources_mib"], dict) or set(budgets["sources_mib"]) != SOURCE_FAMILIES:
        raise ValueError(f"{path.name} [sources_mib] must define exactly {', '.join(sorted(SOURCE_FAMILIES))}")
    return budgets["allowance_bytes"], budgets["sources_mib"], budgets["compiled_mib"]


CACHE_ALLOWANCE_BYTES, SOURCES_BUDGETS_MIB, COMPILED_BUDGETS_MIB = load_budgets(
    Path(__file__).with_name("cache-budgets.toml"))
UNIT = re.compile(r"[0-9a-f]{16}")
PACKAGE_ID = re.compile(r"(?P<kind>registry|sparse|git|path)\+(?P<location>[^#]+)#(?:(?P<name>[^@#]+)@)?(?P<version>\S+)")


def compiled_copies(context: str) -> int:
    return 2 if context == "macos15-x64-workspace-ci-test" else 1


def output(key, value):
    print(f"{key}={value}")
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
            stream.write(f"{key}={value}\n")


def pinned_entries():
    """Every directory and file under the pinned sources, in one order on every host."""
    for name in PINNED_SOURCES:
        if not (ROOT / name).is_dir():
            continue
        yield ROOT / name
        for directory, dirs, files in os.walk(ROOT / name):
            dirs.sort()
            for entry in sorted([*dirs, *files]):
                yield Path(directory) / entry


def pinned_digest():
    digest = hashlib.sha256()
    for path in pinned_entries():
        digest.update(path.relative_to(ROOT).as_posix().encode() + b"\0")
        if path.is_symlink():
            digest.update(os.fsencode(os.readlink(path)) + b"\0")
        elif path.is_file():
            with open(path, "rb") as stream:
                digest.update(hashlib.file_digest(stream, "sha256").digest())
    return digest.hexdigest()


def pin_sources():
    for path in pinned_entries():
        if not path.is_symlink():
            os.utime(path, (PINNED_MTIME, PINNED_MTIME))


def pinned_package(location):
    """Whether a path package's `file://` location lies under the pinned sources."""
    path = Path(url2pathname(urlsplit(location).path))
    return any(path.is_relative_to(ROOT / name) for name in PINNED_SOURCES)


def cache_keys(context):
    dependencies = hashlib.sha256((ROOT / "Cargo.lock").read_bytes())
    compatibility = hashlib.sha256(context.encode())
    compatibility.update(os.fsencode(ROOT))
    compatibility.update(os.fsencode(os.environ.get("CARGO_HOME") or Path.home() / ".cargo"))
    system = platform.system()
    image = hashlib.sha256(platform.platform().encode())
    selections = ["workspace", "app-gui"]
    if context.startswith("ubuntu22-x64-"):
        selections.append("app")
    compatibility.update(json.dumps([CONTEXTS[name] for name in selections]).encode())
    for directory, dirs, files in os.walk(ROOT):
        # Local comparison checkouts are independent workspaces. Traversing
        # them both slows hashing and makes their manifests invalidate ours.
        dirs[:] = sorted(name for name in dirs if name not in ("target", ".git", ".worktrees"))
        if "Cargo.toml" not in files:
            continue
        path = Path(directory) / "Cargo.toml"
        manifest = tomllib.loads(path.read_text(encoding="utf-8"))
        declarations = {key: value for key, value in manifest.items()
                        if key in ("dependencies", "dev-dependencies", "build-dependencies",
                                   "target", "features", "workspace", "patch", "replace")}
        dependencies.update(str(path.relative_to(ROOT)).encode())
        dependencies.update(json.dumps(declarations, sort_keys=True).encode())
        compatibility.update(json.dumps(manifest.get("profile", {}), sort_keys=True).encode())
    inputs = [*sorted((ROOT / ".cargo").glob("*.toml")), ROOT / "rust-toolchain.toml"]
    if system == "Linux":
        inputs.extend((ROOT / "scripts/linux/mold-linker.sh", ROOT / "scripts/install-mold.py"))
    if system == "Windows":
        inputs.append(ROOT / "scripts/windows/windows-lld-linker.cmd")
    for path in inputs:
        if path.exists():
            compatibility.update(path.read_bytes())
    compatibility.update(subprocess.check_output(["rustc", "-vV"]))
    for name, value in sorted(os.environ.items()):
        if name.upper() in ("IMAGEOS", "IMAGEVERSION"):
            image.update(f"{name.upper()}={value}".encode())
        elif name.startswith(("CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_", "RUSTFLAGS", "RUSTC",
                              "CARGO_ENCODED_RUSTFLAGS", "CC", "CXX", "CFLAGS", "CMAKE",
                              "MACOSX_DEPLOYMENT_TARGET", "SDKROOT")):
            compatibility.update(f"{name}={value}".encode())
    restore_key = f"{PREFIX}compiled-{context}-{image.hexdigest()[:16]}.{compatibility.hexdigest()[:16]}-"
    source_prefix = f"{PREFIX}sources-{source_family()}-"
    dependency_hash = dependencies.hexdigest()[:16]
    if context in COMPILED_BUDGETS_MIB:
        # An exact hit never repacks, so new pinned content has to miss it.
        dependencies.update(pinned_digest().encode())
    return {"key": restore_key + dependencies.hexdigest()[:16], "restore-key": restore_key,
            "source-key": source_prefix + dependency_hash, "source-restore-key": source_prefix}


def unit_directory(path):
    """<profile>/build/<package>/<unit>, where Cargo keeps the whole unit a path it reported belongs to."""
    for directory in (path, *path.parents):
        if UNIT.fullmatch(directory.name) and directory.parent.parent.name == "build":
            return "/".join(directory.parts[-4:])
    return None


def build_record():
    """External units, registry crates and pinned units this job's cargo builds compiled or found fresh."""
    logs = sorted(REPORTS.glob("*/cargo-messages.jsonl"))
    if not logs:
        raise RuntimeError(f"no */cargo-messages.jsonl under {REPORTS}; compile with scripts/ci/run.py before packing")
    units, crates, pinned = set(), set(), set()
    for log in logs:
        for line in log.read_text(encoding="utf-8").splitlines():
            message = json.loads(line)
            if "package_id" not in message:
                continue
            package = PACKAGE_ID.fullmatch(message["package_id"])
            if not package or (package["kind"] in ("registry", "sparse") and not package["name"]):
                raise RuntimeError(f"unrecognised cargo package id {message['package_id']!r} in {log}")
            if package["kind"] == "path" and not pinned_package(package["location"]):
                continue  # The rest of the workspace rebuilds from checkout.
            if package["kind"] in ("registry", "sparse"):
                crates.add(f"{package['name']}-{package['version']}")
            for path in [*message.get("filenames", []), *filter(None, [message.get("out_dir")])]:
                unit = unit_directory(Path(path))
                if unit is None:
                    # Skipping it would save a bundle without that unit, and every restore would rebuild it.
                    raise RuntimeError(f"{path} in {log} is not inside <profile>/build/<package>/<unit>; "
                                       "cargo's build directory layout is not the one this cache packs")
                (pinned if package["kind"] == "path" else units).add(unit)
    if not units:
        raise RuntimeError(f"the cargo messages under {REPORTS} report no external unit")
    return units, crates, pinned


def dependency_entries(target, units):
    """The unit directories this job reported; a prefix restore's stale units stay behind."""
    for unit in sorted(units):
        if not (target / unit).is_dir():
            raise RuntimeError(f"cargo reported the unit {unit}, which is not a directory under {target}")
        yield target / unit, f"target/{unit}"


def unit_package(name):
    """The package directory of a unit, or of an archive member inside one: [target/]<profile>/build/<package>/..."""
    parts = name.removeprefix("target/").split("/")
    return parts[2] if len(parts) > 2 and parts[1] == "build" else None


def cargo_metadata():
    return json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT))


def registry_crates(metadata):
    return {f"{package['name']}-{package['version']}" for package in metadata["packages"]
            if (package.get("source") or "").startswith("registry+")}


def registry_entries(cargo_home, kind, crates):
    # Only the current lockfile's crates, so prefix restores never accumulate old versions.
    root = cargo_home / "registry" / kind
    for index in sorted(root.iterdir()) if root.is_dir() else ():
        for path in sorted(index.iterdir()):
            if path.name.removesuffix(".crate") in crates:
                yield path, f"cargo/registry/{kind}/{index.name}/{path.name}"


def directory_entries(cargo_home, *names):
    for name in names:
        if (cargo_home / name).is_dir():
            yield cargo_home / name, "cargo/" + name


def git_checkouts(cargo_home, metadata):
    """Checkouts of the revisions the lockfile pins; cargo names each by a short prefix of its commit."""
    revisions = {package["source"].rpartition("#")[2] for package in metadata["packages"]
                 if (package.get("source") or "").startswith("git+")}
    root = cargo_home / "git/checkouts"
    return [checkout for repository in (sorted(root.iterdir()) if root.is_dir() else ())
            for checkout in sorted(repository.iterdir())
            if any(revision.startswith(checkout.name) for revision in revisions)]


def source_entries(cargo_home, crates, checkouts):
    yield from registry_entries(cargo_home, "cache", crates)
    yield from directory_entries(cargo_home, "registry/index")
    for repository in sorted({checkout.parent.name for checkout in checkouts}):
        yield from directory_entries(cargo_home, f"git/db/{repository}")
    for checkout in checkouts:
        yield checkout, f"cargo/git/checkouts/{checkout.parent.name}/{checkout.name}"


def write_bundle(destination, entries, *, mode, pinned=None):
    def allowed(member):
        # Skip build output at a git checkout's root only; crates have `target` modules (cc).
        parts = Path(member.name).parts
        if parts[:3] == ("cargo", "git", "checkouts") and parts[5:] == ("target",):
            return None
        return member

    destination.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(destination, "w:zst", level=3) as archive:
        manifest = {"version": ARCHIVE_VERSION, "mode": mode}
        if pinned is not None:
            manifest["pinned"] = pinned
        data = json.dumps(manifest).encode()
        if len(data) > MANIFEST_LIMIT:
            raise RuntimeError(f"the {mode} cache manifest is {len(data)} bytes, over the {MANIFEST_LIMIT} a restore accepts")
        member = tarfile.TarInfo("cache-manifest.json")
        member.size = len(data)
        archive.addfile(member, io.BytesIO(data))
        for source, name in entries:
            archive.add(source, arcname=name, filter=allowed)


def pack(destination, entries, *, mode, budget_mib, start, pinned=None):
    if not entries:
        raise RuntimeError(f"nothing to cache for the {mode} bundle")
    write_bundle(destination, entries, mode=mode, pinned=pinned)
    size, budget = destination.stat().st_size, budget_mib * MIB
    report = dict(mode=mode, bytes=size, budget=budget, seconds=round(time.monotonic() - start, 3))
    REPORTS.mkdir(parents=True, exist_ok=True)
    (REPORTS / f"cache-{mode}.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if size > budget:
        destination.unlink()
        raise RuntimeError(f"{mode} cache bundle is {size // MIB} MiB, over its {budget_mib} MiB budget; "
                           "raise it in scripts/ci/cache-budgets.toml within the repository cache allowance")
    print(f"Packed {mode} cache: {size // MIB} of {budget_mib} MiB")


def cache_member(name, mode, cargo_home, target):
    if ".." in name.split("/") or "\\" in name or "//" in name:
        raise ValueError(f"Invalid cache member: {name}")
    if mode == "compiled" and name.startswith("target/ci-test/build/"):
        return target / "ci-test/build", name.removeprefix("target/ci-test/build/")
    if mode == "sources" and name.startswith(("cargo/git/db/", "cargo/git/checkouts/")):
        return cargo_home / "git", name.removeprefix("cargo/git/")
    if name.startswith("cargo/registry/"):
        kind, _, relative = name.removeprefix("cargo/registry/").partition("/")
        if kind in (("src",) if mode == "compiled" else ("index", "cache")):
            return cargo_home / "registry" / kind, relative or "."
    raise ValueError(f"Invalid {mode} cache member: {name}")


def restore(bundle, cargo_home, target, *, expected=None):
    start = time.monotonic()
    with tarfile.open(bundle, "r:zst") as archive:
        members = iter(archive)
        header = next(members, None)
        if not header or header.name != "cache-manifest.json" or not header.isfile() or header.size > MANIFEST_LIMIT:
            raise ValueError("Invalid cache manifest")
        manifest = json.load(archive.extractfile(header))
        mode = manifest.get("mode")
        if (manifest.get("version") != ARCHIVE_VERSION or mode not in ("compiled", "sources")
                or (expected is not None and expected != mode)):
            raise ValueError("Incompatible cache manifest")
        pinned, reused = manifest.get("pinned"), None
        if pinned is not None:
            if (not isinstance(pinned, dict) or not isinstance(pinned.get("digest"), str)
                    or not isinstance(pinned.get("packages"), list)
                    or not all(isinstance(package, str) for package in pinned["packages"])):
                raise ValueError("Invalid cache manifest")
            reused = pinned["digest"] == pinned_digest()
        # Units built from other content stay out: their pinned times would make Cargo trust them.
        stale = set(pinned["packages"]) if reused is False else set()
        for member in members:
            if unit_package(member.name) in stale:
                continue
            destination, member.name = cache_member(member.name, mode, cargo_home, target)
            if member.islnk():
                link_destination, member.linkname = cache_member(member.linkname, mode, cargo_home, target)
                if link_destination != destination:
                    raise ValueError("Cross-root hard link in cache")
            archive.extract(member, destination, filter="data")
    return {"mode": mode, "seconds": round(time.monotonic() - start, 3), "bytes": bundle.stat().st_size,
            "pinned": reused}


def layer_report(layer, prefix):
    if os.environ.get("CI_COLD_CACHE") == "true":
        return {"hit": "bypassed"}
    if layer == "compiled" and os.environ.get("CI_CACHE_COMPILED") == "false":
        return {"hit": "disabled"}
    path = REPORTS / f"cache-unpack-{layer}.json"
    if not os.environ.get(f"{prefix}_MATCHED_KEY"):
        miss = json.loads(path.read_bytes()) if path.exists() else {}
        return {"hit": "miss", "download_seconds": miss.get("download_seconds")}
    report = json.loads(path.read_bytes())
    report["hit"] = "exact" if os.environ.get(f"{prefix}_HIT") == "true" else "prefix"
    return report


def report_restore():
    REPORTS.mkdir(parents=True, exist_ok=True)
    compiled = layer_report("compiled", "CI_CACHE")
    sources = layer_report("sources", "CI_SOURCE")
    details = {
        "mode": compiled.get("mode") or sources.get("mode") or sources["hit"],
        "compiled": compiled, "sources": sources,
        "seconds": round(compiled.get("seconds", 0) + sources.get("seconds", 0), 3),
        "bytes": compiled.get("bytes", 0) + sources.get("bytes", 0),
    }
    details.update({name: os.environ.get(name, "") for name in (
        "CI_CACHE_HIT", "CI_CACHE_RESTORED", "CI_COLD_CACHE", "CI_CACHE_CONTEXT",
        "CI_CACHE_KEY", "CI_CACHE_MATCHED_KEY", "CI_SOURCE_KEY", "CI_SOURCE_HIT", "CI_SOURCE_MATCHED_KEY")})
    (REPORTS / "cache-restore.json").write_text(json.dumps(details, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(details, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["key", "check-compiled", "pack-compiled", "pack-sources",
                                               "restore", "state", "record-upload"])
    parser.add_argument("--context", default="local")
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--layer", choices=("sources", "compiled"))
    parser.add_argument("--matched", choices=("true", "false"), default="true")
    parser.add_argument("--transfer-start", type=float)
    parser.add_argument("--cargo-home", type=Path, default=Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")))
    parser.add_argument("--target", type=Path, default=ROOT / "target")
    args = parser.parse_args()
    start = time.monotonic()
    elapsed = round(start - args.transfer_start, 3) if args.transfer_start is not None else None
    if args.operation == "key":
        for key, value in cache_keys(args.context).items():
            output(key, value)
        output("compiled", str(args.context in COMPILED_BUDGETS_MIB).lower())
    elif args.operation == "state":
        report_restore()
    elif args.operation == "record-upload":
        if not args.layer or elapsed is None:
            parser.error("record-upload requires --layer and --transfer-start")
        path = REPORTS / f"cache-{args.layer}.json"
        report = json.loads(path.read_bytes())
        report["upload_seconds"] = elapsed
        path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    elif args.operation == "pack-sources":
        metadata = cargo_metadata()
        entries = source_entries(args.cargo_home, registry_crates(metadata), git_checkouts(args.cargo_home, metadata))
        pack(args.bundle, list(entries), mode="sources", start=start,
             budget_mib=SOURCES_BUDGETS_MIB[source_family()])
    elif args.operation == "check-compiled":
        units, _, pinned = build_record()
        print(f"The compiled cache would hold {len(list(dependency_entries(args.target, units)))} external "
              f"and {len(list(dependency_entries(args.target, pinned)))} pinned units")
    elif args.operation == "pack-compiled":
        if args.context not in COMPILED_BUDGETS_MIB:
            parser.error(f"{args.context} has no compiled bundle budget in cache-budgets.toml")
        units, built_crates, pinned = build_record()
        entries = [*registry_entries(args.cargo_home, "src", built_crates),
                   *dependency_entries(args.target, units | pinned)]
        pack(args.bundle, entries, mode="compiled", start=start, budget_mib=COMPILED_BUDGETS_MIB[args.context],
             pinned={"digest": pinned_digest(), "packages": sorted({unit_package(unit) for unit in pinned})})
    else:
        if not args.layer or not args.bundle:
            parser.error("restore requires --layer and --bundle")
        report = {"bytes": 0, "seconds": 0}
        if args.matched == "true":
            report = restore(args.bundle, args.cargo_home, args.target, expected=args.layer)
        if args.layer == "compiled":
            # Every build pins, the one that packs included, so the next checkout matches what it built against.
            pin_sources()
        report["download_seconds"] = elapsed
        REPORTS.mkdir(parents=True, exist_ok=True)
        (REPORTS / f"cache-unpack-{args.layer}.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if args.operation in ("key", "restore", "pack-compiled", "pack-sources"):
        output("transfer-start", time.monotonic())


if __name__ == "__main__":
    try:
        main()
    except RuntimeError as error:
        print(f"::error::{error}", file=sys.stderr)
        sys.exit(1)

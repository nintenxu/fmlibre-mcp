"""Packs fmlibre-mcp into a Claude Desktop extension (.mcpb): a zip with manifest.json at its root.

    python bundle/pack.py --windows path/to/fmlibre-mcp.exe --macos path/to/fmlibre-mcp --out dist/

Either binary may be left out; the bundle then lists only the platform it has. The manifest's version must match
Cargo.toml's, so that a release cannot ship a bundle that says another version.
"""

import argparse
import json
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def cargo_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        sys.exit("No version in Cargo.toml")
    return match.group(1)


def add(archive: zipfile.ZipFile, source: Path, name: str, executable: bool = False) -> None:
    info = zipfile.ZipInfo.from_file(source, name)
    info.compress_type = zipfile.ZIP_DEFLATED
    # Unix permissions in the high bits: rwxr-xr-x for a binary, rw-r--r-- otherwise, so macOS can run it.
    info.external_attr = ((0o100755 if executable else 0o100644) << 16)
    archive.writestr(info, source.read_bytes())


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--windows", type=Path, help="the Windows fmlibre-mcp.exe")
    parser.add_argument("--macos", type=Path, help="the macOS fmlibre-mcp binary")
    parser.add_argument("--out", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    if not args.windows and not args.macos:
        sys.exit("Give --windows and/or --macos")

    manifest = json.loads((ROOT / "bundle" / "manifest.json").read_text(encoding="utf-8"))
    version = cargo_version()
    if manifest["version"] != version:
        sys.exit(f"bundle/manifest.json says {manifest['version']}, Cargo.toml says {version}: make them match")

    platforms = []
    if args.windows:
        platforms.append("win32")
    if args.macos:
        platforms.append("darwin")
    manifest["compatibility"]["platforms"] = platforms

    args.out.mkdir(parents=True, exist_ok=True)
    target = args.out / "fmlibre-mcp.mcpb"
    with zipfile.ZipFile(target, "w") as archive:
        info = zipfile.ZipInfo("manifest.json")
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o100644 << 16
        archive.writestr(info, json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
        if args.windows:
            add(archive, args.windows, "server/fmlibre-mcp.exe", executable=True)
        if args.macos:
            add(archive, args.macos, "server/fmlibre-mcp", executable=True)
        add(archive, ROOT / "LICENSE", "LICENSE")
        add(archive, ROOT / "README.md", "README.md")
    print(f"{target} ({target.stat().st_size} bytes, {', '.join(platforms)})")


if __name__ == "__main__":
    main()

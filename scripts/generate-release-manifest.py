#!/usr/bin/env python3
"""Generate oDoT release `manifest.json` from flattened release artifacts and `SHA256SUMS.txt`.

Usage:
    python3 scripts/generate-release-manifest.py \
        --dir dist-all \
        --tag v1.1.0 \
        --repo KAI-SHUNG/oDoT \
        --out dist-all/manifest.json
"""

from __future__ import annotations

import argparse
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_sha256sums(sums_path: Path) -> dict[str, str]:
    result: dict[str, str] = {}
    if not sums_path.is_file():
        return result
    for raw in sums_path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line:
            continue
        parts = line.split(maxsplit=1)
        if len(parts) == 2:
            digest, filename = parts[0].strip(), parts[1].strip().lstrip("*")
            result[filename] = digest
    return result


def detect_arch(name_lower: str) -> str:
    if any(k in name_lower for k in ("aarch64", "arm64")):
        return "aarch64"
    if any(k in name_lower for k in ("x86_64", "amd64", "x64")):
        return "x86_64"
    return "x86_64"


def classify_artifact(name: str) -> tuple[str, str, str, str] | None:
    """Return `(component, os, arch, format)` or `None` for non-artifact metadata files."""
    lower = name.lower()
    if lower in ("sha256sums.txt", "manifest.json") or lower.endswith(".sig"):
        return None

    arch = detect_arch(lower)

    if lower.startswith("odot-server-"):
        os_name = "linux" if "linux" in lower else ("windows" if "windows" in lower else "macos")
        fmt = "zip" if lower.endswith(".zip") else "tar.gz"
        return ("server", os_name, arch, fmt)

    if lower.startswith("odot-web-host-"):
        os_name = "linux" if "linux" in lower else ("windows" if "windows" in lower else "macos")
        fmt = "zip" if lower.endswith(".zip") else "tar.gz"
        return ("web_host", os_name, arch, fmt)

    if lower.startswith("odot-cli-"):
        os_name = "windows" if "windows" in lower else ("macos" if "darwin" in lower or "macos" in lower else "linux")
        fmt = "zip" if lower.endswith(".zip") else "tar.gz"
        return ("cli", os_name, arch, fmt)

    if lower.endswith("-setup.exe") or lower.endswith(".exe"):
        return ("desktop", "windows", arch, "nsis")
    if lower.endswith(".msi"):
        return ("desktop", "windows", arch, "msi")
    if lower.endswith(".appimage"):
        return ("desktop", "linux", arch, "appimage")
    if lower.endswith(".deb"):
        return ("desktop", "linux", arch, "deb")
    if lower.endswith(".rpm"):
        return ("desktop", "linux", arch, "rpm")
    if lower.endswith(".dmg"):
        return ("desktop", "macos", arch, "dmg")

    return None


def build_manifest(artifact_dir: Path, tag: str, repo: str) -> dict[str, Any]:
    version = tag.strip().lstrip("vV")
    sums = parse_sha256sums(artifact_dir / "SHA256SUMS.txt")
    base_dl = f"https://github.com/{repo}/releases/download/{tag}"

    components: dict[str, dict[str, Any]] = {
        "server": {"version": version, "artifacts": []},
        "web_host": {"version": version, "artifacts": []},
        "desktop": {"version": version, "artifacts": []},
        "cli": {"version": version, "artifacts": []},
    }

    for entry in sorted(artifact_dir.iterdir(), key=lambda p: p.name):
        if not entry.is_file():
            continue
        classified = classify_artifact(entry.name)
        if not classified:
            continue
        comp, os_name, arch, fmt = classified
        digest = sums.get(entry.name) or sha256_file(entry)
        components[comp]["artifacts"].append(
            {
                "os": os_name,
                "arch": arch,
                "format": fmt,
                "name": entry.name,
                "url": f"{base_dl}/{entry.name}",
                "sha256": digest,
            }
        )

    return {
        "schema_version": 1,
        "tag": tag,
        "published_at": datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z"),
        "release_url": f"https://github.com/{repo}/releases/tag/{tag}",
        "api_version": 1,
        "min_client_version": {
            "web": "1.0.0",
            "desktop": "1.0.0",
            "cli": "1.0.0",
        },
        "components": components,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate oDoT release manifest.json")
    parser.add_argument("--dir", required=True, type=Path, help="Flattened release artifacts directory")
    parser.add_argument("--tag", required=True, help="Release git tag (e.g. v1.1.0)")
    parser.add_argument("--repo", default="KAI-SHUNG/oDoT", help="GitHub owner/repo")
    parser.add_argument("--out", type=Path, help="Output manifest.json path (defaults to <dir>/manifest.json)")
    args = parser.parse_args()

    out_path = args.out or (args.dir / "manifest.json")
    manifest = build_manifest(args.dir, args.tag, args.repo)
    out_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Generated {out_path} for {args.tag} ({sum(len(c['artifacts']) for c in manifest['components'].values())} artifacts)")


if __name__ == "__main__":
    main()

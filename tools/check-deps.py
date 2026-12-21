#!/usr/bin/env python3
"""Check crate dependencies against the crate-class table.

The rules are in ARCHITECTURE.md ("Dependency rule"). This script reads every
crates/*/Cargo.toml and fails on any workspace dependency the table forbids.
Standard library only (Python 3.11+ for tomllib).

Usage: python tools/check-deps.py        (exit 0 = clean, 1 = violations)
"""

from __future__ import annotations

import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = ROOT / "crates"

# Keep this table in step with ARCHITECTURE.md.
CLASSES: dict[str, set[str]] = {
    "foundation": {
        "aai-core", "aai-storage", "aai-gateway", "aai-security", "aai-oauth",
    },
    "domain": {
        "aai-tools", "aai-router", "aai-tasks", "aai-org", "aai-memory",
        "aai-comms", "aai-git", "aai-browser", "aai-wintest", "aai-mcp",
        "aai-automation", "aai-analytics", "aai-backup", "aai-planner",
        "aai-bridge",
        # new (December 2026)
        "aai-budget", "aai-undo", "aai-digest", "aai-models", "aai-staffing",
        "aai-jobs", "aai-notify", "aai-ownerlink", "aai-presence",
        "aai-context", "aai-voice",
    },
    "tool": {
        "aai-runtime", "aai-skills",
        # new
        "aai-retools", "aai-codeindex", "aai-researchkit", "aai-extagent",
    },
    "adapter": {
        "aai-checkup", "aai-bundle", "aai-runreport", "aai-reposync",
        "aai-ciwatch", "aai-projectkit",
    },
    "composition": {"aai-workforce", "aai-toolkit", "aai-assistant"},
    "app": {"aai-app"},
    "test": {"aai-e2e", "aai-proptests"},
}

# Crates added in December 2026 (docs/architecture/NEW_CRATES.md). A new crate
# never depends on another new crate; it declares a trait instead.
NEW_CRATES = {
    "aai-budget", "aai-checkup", "aai-undo", "aai-bundle", "aai-digest",
    "aai-runreport", "aai-models", "aai-staffing", "aai-jobs", "aai-retools",
    "aai-reposync", "aai-projectkit", "aai-ciwatch", "aai-ownerlink",
    "aai-extagent", "aai-codeindex", "aai-notify", "aai-researchkit",
    "aai-context",
}

# Crates that may use aai-gateway only for these names (the OS secret store).
GATEWAY_LIMITED = {"aai-ownerlink": {"SecretStore"}, "aai-extagent": {"SecretStore"}}


def allowed_classes(cls: str) -> set[str] | None:
    """Classes a crate of class `cls` may depend on. None means anything."""
    return {
        "foundation": {"foundation"},
        "domain": {"foundation"},
        "tool": {"foundation"},  # plus aai-tools, see below
        "adapter": {"foundation", "domain", "tool"},
        "composition": {"foundation", "domain", "tool", "adapter", "composition"},
        "app": {"foundation", "domain", "tool", "adapter", "composition"},
        "test": None,
    }[cls]


def class_of(name: str) -> str | None:
    for cls, names in CLASSES.items():
        if name in names:
            return cls
    return None


def dep_names(table: dict) -> list[str]:
    out = []
    for key, val in table.items():
        if isinstance(val, dict) and "package" in val:
            out.append(val["package"])
        else:
            out.append(key)
    return out


def normal_deps(manifest: dict) -> list[str]:
    """[dependencies] and [build-dependencies], target-specific ones included.
    Dev-dependencies are not checked."""
    names = []
    tables = [manifest]
    tables += list(manifest.get("target", {}).values())
    for t in tables:
        for section in ("dependencies", "build-dependencies"):
            names += dep_names(t.get(section, {}))
    return names


def gateway_uses(crate_dir: Path) -> set[str]:
    """Names imported or referenced through `aai_gateway::` in src/."""
    names: set[str] = set()
    for rs in (crate_dir / "src").rglob("*.rs"):
        text = rs.read_text(encoding="utf-8", errors="replace")
        for m in re.finditer(r"aai_gateway::(\{[^}]*\}|[A-Za-z_][A-Za-z0-9_]*)", text):
            item = m.group(1)
            if item.startswith("{"):
                for part in item.strip("{}").split(","):
                    part = part.strip().split("::")[0].split(" as ")[0].strip()
                    if part:
                        names.add(part)
            else:
                names.add(item)
    return names


def main() -> int:
    manifests = sorted(CRATES.glob("*/Cargo.toml"))
    workspace = {}
    for path in manifests:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
        name = data.get("package", {}).get("name", path.parent.name)
        workspace[name] = (path, data)

    problems: list[str] = []
    for name, (path, data) in sorted(workspace.items()):
        cls = class_of(name)
        if cls is None:
            problems.append(f"{name}: not in the class table; add it to "
                            "ARCHITECTURE.md and tools/check-deps.py")
            continue
        allowed = allowed_classes(cls)
        for dep in sorted(set(normal_deps(data))):
            if dep not in workspace:
                continue  # external crate
            dcls = class_of(dep)
            if dcls == "test":
                problems.append(f"{name} ({cls}) -> {dep}: nothing may depend on a test crate")
                continue
            if cls == "test":
                continue
            if name in NEW_CRATES and dep in NEW_CRATES:
                problems.append(f"{name} ({cls}) -> {dep}: a new crate may not "
                                "depend on another new crate; use a trait")
                continue
            if cls == "tool" and dep == "aai-tools":
                continue
            if cls == "adapter" and dcls == "adapter":
                problems.append(f"{name} (adapter) -> {dep}: adapters may not "
                                "depend on each other")
                continue
            if dcls not in allowed:
                problems.append(f"{name} ({cls}) -> {dep} ({dcls}): not allowed "
                                f"for class {cls}")

    for name, ok in GATEWAY_LIMITED.items():
        if name not in workspace:
            continue
        crate_dir = workspace[name][0].parent
        extra = gateway_uses(crate_dir) - ok
        if extra:
            problems.append(f"{name}: uses aai-gateway beyond {sorted(ok)}: "
                            f"{', '.join(sorted(extra))}")

    for p in problems:
        print(f"VIOLATION {p}")
    print(f"checked {len(workspace)} crates, {len(problems)} violation(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())

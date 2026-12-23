#!/usr/bin/env python3
"""Rename the product from AmericanAI to RivoBot in the tracked files of this repository.

Run from anywhere inside the repository (Python 3.9+, standard library only):

    python tools/rebrand/rivobot.py            change the files, then print the report
    python tools/rebrand/rivobot.py --check    change nothing; exit 1 if a file would change
    python tools/rebrand/rivobot.py --quiet    print only the summary, not every kept line

It is safe to run again on a later tree: a second run changes nothing. Only the product name
is replaced, as two spellings: "AmericanAI" and "American AI" (case-sensitive). Lower-case and
upper-case forms ("americanai.db", "com.americanai.desktop", "AMERICANAI_DATA_DIR") are
identifiers of files, settings and stored data, never shown as the name, and stay as they are.

What stays, and why, is decided by the rules below. Every occurrence left behind is listed in
the report with its rule, so nothing stays by accident.

Keeping one line by hand: put "rebrand:keep" and the reason in a comment on that line. A line
that names both RivoBot and AmericanAI is treated as a deliberate mention ("formerly
AmericanAI") and kept.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

OLD = re.compile(r"AmericanAI|American AI")
NEW = "RivoBot"
# Any spelling of the old name, used only for the report of what is left.
ANY_OLD = re.compile(r"american[ ._-]?ai", re.IGNORECASE)

# Whole files that are never changed: (pattern on the path relative to the root, reason).
DENY_PATHS: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"^crates/aai-storage/migrations/"), "database migrations are append-only"),
    (re.compile(r"(^|/)fixtures/"), "test fixtures represent data written by old versions"),
    (
        re.compile(r"^marketplace/skills/"),
        "published official skills are pinned by SHA-256 in skills-index.json; "
        "changing their text needs a new version of each skill",
    ),
    (re.compile(r"^docs/releases/v0\.1\.[0-4]\.md$"), "release notes of versions before 0.1.5 are history"),
    (re.compile(r"^tools/rebrand/"), "this tool names the old name on purpose"),
    (re.compile(r"^apps/desktop/src/lib/i18n/brand\.test\.ts$"), "the check that the old name does not come back"),
    (re.compile(r"(^|/)LICEN[CS]E(\.\w+)?$"), "licence text is legal text"),
    (re.compile(r"(^|/)(Cargo\.lock|pnpm-lock\.yaml|package-lock\.json)$"), "lock files are generated"),
]

# Inside a line: spans that stay even where the rest of the line changes.
PROTECTED: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"AmericanAI_0\.1\.[0-4]_"), "file name of an installer that was published under the old name"),
    (re.compile(r"\b[A-Za-z]:[\\/]{1,2}AmericanAI[\w-]*"), "a folder on the developer's own disk"),
]

# Files where only part of the text is current; the rest is the record of older releases.
# CHANGELOG.md: everything from the first heading of a release before 0.1.5 is history.
HISTORY_START = {"CHANGELOG.md": re.compile(r"^## v0\.1\.[0-4]\b")}
# What's new lines of releases before 0.1.5, in every language.
HISTORY_LINE = [
    (re.compile(r"^apps/desktop/src/lib/i18n/locales/[^/]+/whatsNew\.ts$"), re.compile(r"[\"']v0_1_[0-4]\.")),
]

KEEP_MARK = "rebrand:keep"

# Grammar the plain swap would break, applied first. French elides before a vowel ("d'AmericanAI")
# but not before R ("de RivoBot"); Swedish writes the genitive of an abbreviation with a colon
# ("AmericanAI:s") but not of a word ("RivoBots"). Gender agreement (Polish "RivoBot zostało")
# cannot be fixed by pattern: new translations need a person who reads that language.
GRAMMAR: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"\b([dD]|[qQ]u)['’]AmericanAI"), r"\1e RivoBot"),
    (re.compile(r"AmericanAI:s\b"), "RivoBots"),
    # English: "an AmericanAI backup" becomes "a RivoBot backup".
    (re.compile(r"\b([Aa])n (?:AmericanAI|American AI)\b"), r"\1 RivoBot"),
    # The wordmark drawn in two weights: "American" + bold "AI" becomes "Rivo" + bold "Bot".
    (re.compile(r"\bAmerican(</tspan>\s*<tspan[^>]*>|<span className=\"wordmark-strong\">)AI\b"), r"Rivo\1Bot"),
]


def has_old(text: str) -> bool:
    return bool(OLD.search(text) or any(p.search(text) for p, _ in GRAMMAR))


def swap(text: str) -> str:
    for pattern, replacement in GRAMMAR:
        text = pattern.sub(replacement, text)
    return OLD.sub(NEW, text)


def repo_root() -> Path:
    out = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True)
    return Path(out.stdout.strip())


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(["git", "ls-files", "-z"], cwd=root, capture_output=True, check=True)
    return [p for p in out.stdout.decode("utf-8").split("\0") if p]


def read_text(path: Path) -> str | None:
    data = path.read_bytes()
    if b"\0" in data[:8192]:
        return None
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def denied(rel: str) -> str | None:
    for pattern, reason in DENY_PATHS:
        if pattern.search(rel):
            return reason
    return None


def keep_reason(rel: str, line: str, in_history: bool) -> str | None:
    """Why this whole line stays, or None if it may change."""
    if in_history:
        return "history: an entry of a release before 0.1.5"
    for path_rule, line_rule in HISTORY_LINE:
        if path_rule.search(rel) and line_rule.search(line):
            return "history: What's new of a release before 0.1.5"
    if KEEP_MARK in line:
        after = line.split(KEEP_MARK, 1)[1].strip(" :-—*/#>")
        return f"marked {KEEP_MARK}" + (f": {after}" if after else "")
    if NEW in line and OLD.search(line):
        return "names both: a deliberate mention of the old name"
    return None


def rename_line(line: str) -> str:
    """Replace the old name outside protected spans."""
    spans: list[tuple[int, int]] = []
    for pattern, _ in PROTECTED:
        spans += [m.span() for m in pattern.finditer(line)]
    if not spans:
        return swap(line)
    out, at = [], 0
    for start, end in sorted(spans):
        if start < at:
            continue
        out.append(swap(line[at:start]))
        out.append(line[start:end])
        at = end
    out.append(swap(line[at:]))
    return "".join(out)


def protected_reason(line: str) -> str | None:
    for pattern, reason in PROTECTED:
        if pattern.search(line):
            return reason
    return None


def process(rel: str, text: str) -> tuple[str, list[tuple[int, str, str]]]:
    """The new text and the old-name occurrences left in it: (line number, reason, line)."""
    kept: list[tuple[int, str, str]] = []
    history_rule = HISTORY_START.get(rel)
    in_history = False
    lines = text.split("\n")
    for i, line in enumerate(lines):
        if history_rule and history_rule.search(line):
            in_history = True
        reason = keep_reason(rel, line, in_history)
        new = line if reason else rename_line(line)
        lines[i] = new
        if ANY_OLD.search(new):
            if reason is None:
                reason = protected_reason(new) if OLD.search(new) else None
            if reason is None:
                forms = sorted(set(m.group(0) for m in ANY_OLD.finditer(new)))
                reason = "identifier, not the shown name: " + ", ".join(forms)
            kept.append((i + 1, reason, new.strip()))
    return "\n".join(lines), kept


def main() -> int:
    parser = argparse.ArgumentParser(description="Rename AmericanAI to RivoBot.")
    parser.add_argument("--check", action="store_true", help="change nothing; exit 1 if something would change")
    parser.add_argument("--quiet", action="store_true", help="summarise what stays instead of listing every line")
    args = parser.parse_args()
    # The report quotes lines in every language; a Windows console code page cannot show all.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

    root = repo_root()
    changed: list[tuple[str, int]] = []
    kept_lines: dict[str, list[tuple[str, int, str]]] = defaultdict(list)
    kept_files: dict[str, list[str]] = defaultdict(list)
    unreadable: list[str] = []

    for rel in tracked_files(root):
        path = root / rel
        if not path.is_file():
            continue
        text = read_text(path)
        if text is None:
            if ANY_OLD.search(path.read_bytes().decode("latin-1")):
                unreadable.append(rel)
            continue
        if not (ANY_OLD.search(text) or has_old(text)):
            continue
        reason = denied(rel)
        if reason:
            kept_files[reason].append(rel)
            continue
        new, kept = process(rel, text)
        if new != text:
            count = sum(a != b for a, b in zip(text.split("\n"), new.split("\n")))
            changed.append((rel, count))
            if not args.check:
                # Keep the file's own line endings and encoding: only the name changes.
                path.write_bytes(new.encode("utf-8"))
        for line_no, why, line in kept:
            kept_lines[why].append((rel, line_no, line))

    verb = "would change" if args.check else "changed"
    print(f"== Files {verb}: {len(changed)} ({sum(c for _, c in changed)} lines)")
    for rel, count in changed:
        print(f"  {rel}  ({count})")

    print("\n== Whole files left as they are")
    for reason, files in sorted(kept_files.items()):
        print(f"  {reason}: {len(files)} file(s)")
        for rel in files:
            print(f"    {rel}")
    if unreadable:
        print("  binary or not UTF-8, not changed:")
        for rel in unreadable:
            print(f"    {rel}")

    print("\n== Lines that still name the old name, by reason")
    for reason, items in sorted(kept_lines.items(), key=lambda kv: (kv[0].startswith("identifier"), kv[0])):
        print(f"  {reason}: {len(items)}")
        if args.quiet and reason.startswith("identifier"):
            continue
        for rel, line_no, line in items:
            print(f"    {rel}:{line_no}: {line[:160]}")
    if args.quiet:
        ids = Counter(m.group(0) for r, items in kept_lines.items() if r.startswith("identifier")
                      for _, _, line in items for m in ANY_OLD.finditer(line))
        print("  identifier spellings: " + ", ".join(f"{k} ({v})" for k, v in ids.most_common()))

    return 1 if args.check and changed else 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Rename the product Siftshot → Shotseer across the repository. Re-runnable and idempotent.

Run it from anywhere inside the checkout (it works on the repository it lives in):

    python3 scripts/rename-to-shotseer.py            # rewrite and `git mv`
    python3 scripts/rename-to-shotseer.py --dry-run  # list what would change
    python3 scripts/rename-to-shotseer.py --check    # exit 1 if anything is left to rename

then `cargo xtask gen` (generated files come from the renamed source) and commit. After merging a branch that still
says Siftshot (made before the rename), run it again, then `cargo xtask gen`: a second run over renamed files
changes nothing.

What it does, on every file git knows (tracked, plus untracked files that aren't ignored):

* every spelling of the old name, case kept letter by letter (the two names are both eight letters):
  `siftshot` → `shotseer`, `Siftshot` → `Shotseer`, `SIFTSHOT` → `SHOTSEER` (so `SIFTSHOT_TEST_INSTANCE` →
  `SHOTSEER_TEST_INSTANCE`, `SiftshotApp` → `ShotseerApp`, `io.github.siftshot` → `io.github.shotseer`,
  `siftshot://`, `_siftshot._tcp`, `.siftshot`, `siftshot:Edit`, the XMP namespace URI, crate and binary names,
  `isaacrowntree.com/siftshot/`, `github.com/isaacrowntree/siftshot`, …);
* the same in file and folder names (`git mv`);
* binary files (pictures, fonts, fuzz seeds) are left as they are; text art is re-rendered by `cargo xtask art`.

What it leaves alone on purpose:

* `KEEP_FILES`: the code that migrates a library or a computer from the old name (it has to name the old paths),
  and this script;
* any line matching `KEEP_LINE`: history notes (the ADR index, the changelog, CLAUDE.md's line on
  the migration) say what the product was called and what moves.
"""

import argparse
import os
import re
import subprocess
import sys

OLD = "siftshot"
NEW = "shotseer"
assert len(OLD) == len(NEW)

KEEP_FILES = {
    "scripts/rename-to-shotseer.py",
    # The migration from the old name: `.siftshot` → `.shotseer`, the old XMP namespace, data dirs, keychain.
    "src/old_name.rs",
    "xtask/src/old_name.rs",
}

# A line that says something about the old name on purpose: "called Siftshot until …", "renamed from Siftshot",
# or an old spelling followed by an arrow ("`.siftshot` → `.shotseer`": what moves).
KEEP_LINE = re.compile(r"called siftshot until|renamed from siftshot|siftshot\S*\s*→", re.IGNORECASE)

WORD = re.compile(OLD, re.IGNORECASE)


def same_case(found: str) -> str:
    """`NEW` with the case of `found`, letter by letter (`SiftShot` → `ShotSeer`)."""
    return "".join(n.upper() if f.isupper() else n for f, n in zip(found, NEW))


def rename_text(text: str) -> str:
    if not WORD.search(text):
        return text
    out = []
    for line in text.splitlines(keepends=True):
        if KEEP_LINE.search(line):
            out.append(line)
        else:
            out.append(WORD.sub(lambda m: same_case(m.group(0)), line))
    return "".join(out)


def repo_root() -> str:
    here = os.path.dirname(os.path.abspath(__file__))
    return subprocess.check_output(["git", "-C", here, "rev-parse", "--show-toplevel"], text=True).strip()


def files(root: str) -> list[str]:
    out = subprocess.check_output(["git", "-C", root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"])
    seen = []
    for f in out.decode("utf-8").split("\0"):
        if f and f not in seen and os.path.isfile(os.path.join(root, f)) and not os.path.islink(os.path.join(root, f)):
            seen.append(f)
    return seen


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--dry-run", action="store_true", help="list what would change, change nothing")
    ap.add_argument("--check", action="store_true", help="exit 1 if anything is left to rename (changes nothing)")
    a = ap.parse_args()
    write = not (a.dry_run or a.check)
    root = repo_root()
    changed, moved = [], []

    for f in files(root):
        if f in KEEP_FILES:
            continue
        p = os.path.join(root, f)
        with open(p, "rb") as fh:
            raw = fh.read()
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            continue  # binary
        new = rename_text(text)
        if new != text:
            changed.append(f)
            if write:
                with open(p, "wb") as fh:
                    fh.write(new.encode("utf-8"))

    # Paths: file names first (their folders still under the old names), then folders, deepest first.
    tracked = set(subprocess.check_output(["git", "-C", root, "ls-files", "-z"]).decode("utf-8").split("\0"))
    paths = [f for f in files(root) if f not in KEEP_FILES and WORD.search(f)]
    folders = set()
    for f in paths:
        parts = f.split("/")
        target = "/".join(parts[:-1] + [rename_text(parts[-1])])
        if target != f:
            moved.append((f, target))
            if write:
                git_mv(root, f, target, f in tracked)
        folders.update("/".join(parts[: i + 1]) for i in range(len(parts) - 1) if WORD.search(parts[i]))
    for d in sorted(folders, key=lambda s: -s.count("/")):
        parent, name = os.path.split(d)
        target = os.path.join(parent, rename_text(name))
        moved.append((d + "/", target + "/"))
        if write:
            git_mv(root, d, target, True)

    for f in changed:
        print(f"text  {f}")
    for f, t in moved:
        print(f"move  {f} → {t}")
    if not changed and not moved:
        print("nothing left to rename")
    if a.check and (changed or moved):
        return 1
    return 0


def git_mv(root: str, src: str, dst: str, tracked: bool) -> None:
    os.makedirs(os.path.dirname(os.path.join(root, dst)) or root, exist_ok=True)
    if os.path.exists(os.path.join(root, dst)) and os.path.normcase(src) != os.path.normcase(dst):
        sys.exit(f"{dst} exists already: merge it with {src} by hand, then run again")
    if tracked:
        # Through a temporary name: on a case-insensitive disk `git mv a A` needs it.
        tmp = dst + ".rename-tmp"
        subprocess.check_call(["git", "-C", root, "mv", src, tmp])
        subprocess.check_call(["git", "-C", root, "mv", tmp, dst])
    else:
        os.rename(os.path.join(root, src), os.path.join(root, dst))


if __name__ == "__main__":
    sys.exit(main())

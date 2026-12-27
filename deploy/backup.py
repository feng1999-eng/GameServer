#!/usr/bin/python3
"""Root-only online backup. Retain seven successful copies in a private directory."""
import datetime, os, pathlib, sqlite3

os.umask(0o077)
root = pathlib.Path("/var/backups/game-relay")
root.mkdir(mode=0o700, parents=True, exist_ok=True)
stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
work = root / (stamp + ".partial")
src = sqlite3.connect("file:/var/lib/game-relay/saves.db?mode=ro", uri=True)
dst = sqlite3.connect(work)
try:
    src.backup(dst)
    if dst.execute("pragma integrity_check").fetchall() != [("ok",)]:
        raise RuntimeError("database integrity check failed")
    dst.execute("pragma journal_mode=delete")
finally:
    dst.close()
    src.close()
work.rename(work.with_suffix(".db"))
for old in sorted(root.glob("????????T????????????Z.db"))[:-7]:
    old.unlink()

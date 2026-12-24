#!/usr/bin/python3
"""Vernier plugin API v1: read-only metadata demonstration, no dependencies."""
import json
import os
import stat
import sys

if os.environ.get("VERNIER_PLUGIN_API") != "1" or len(sys.argv) != 2:
    raise SystemExit("Start this plugin through Vernier, with one selected path.")
path = os.path.abspath(sys.argv[1])
info = os.lstat(path)
print(json.dumps({
    "path": path,
    "type": "directory" if stat.S_ISDIR(info.st_mode) else "file" if stat.S_ISREG(info.st_mode) else "other",
    "size_bytes": info.st_size,
    "permissions": stat.filemode(info.st_mode),
    "modified_unix": info.st_mtime,
}, ensure_ascii=False, indent=2))

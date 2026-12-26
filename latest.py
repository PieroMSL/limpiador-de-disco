"""Crea latest.json, el archivo que la app consulta para actualizarse.

Uso: python latest.py PieroMSL/limpiador-de-disco v1.1.0 carpeta_con_instaladores_y_firmas
"""
import datetime
import json
import pathlib
import sys

repo, tag, folder = sys.argv[1:]
KINDS = {"instalador.exe": ["windows-x86_64"], "AppImage": ["linux-x86_64"], "app.tar.gz": ["darwin-x86_64", "darwin-aarch64"]}
platforms = {}
for sig in pathlib.Path(folder).glob("*.sig"):
    name = sig.name[:-4]
    for end, keys in KINDS.items():
        if name.endswith(end):
            for key in keys:
                platforms[key] = {"signature": sig.read_text().strip(), "url": f"https://github.com/{repo}/releases/download/{tag}/{name}"}
assert platforms, "no hay firmas"
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
(pathlib.Path(folder) / "latest.json").write_text(json.dumps({"version": tag.removeprefix("v"), "pub_date": now, "platforms": platforms}, indent=2))

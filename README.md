<p align="center"><img src="src-tauri/icons/128x128.png" alt="" width="96"></p>
<h1 align="center">Limpiador de disco</h1>

Aplicación de escritorio para Windows, Linux y macOS que muestra qué ocupa tus discos, recomienda qué borrar y lo limpia con seguridad. Está hecha en Rust con [Tauri](https://tauri.app). Solo usa internet para buscar actualizaciones en este repositorio.

**[Descargar la última versión](../../releases/latest)**

## Qué hace

- **Resumen:** estado de cada disco, qué lo ocupa y recomendaciones.
- **Qué borrar:** sugerencias por disco (cachés, compilaciones, copias viejas, instaladores) que marcas y borras ahí mismo.
- **Limpieza:** cachés y temporales que los programas crean otra vez.
- **Explorador:** mapa visual de carpetas.
- **Archivos grandes y duplicados:** compara el contenido, no solo el nombre. También encuentra carpetas repetidas enteras.
- **Mover a otro disco:** copia, comprueba cada archivo y recién después quita el original.
- **Avisos:** revisión diaria opcional si queda poco espacio. Nunca borra sola.

## Cómo te protege

- Nada se borra sin tu confirmación.
- Bloquea carpetas del sistema, programas instalados, datos de programas y tus carpetas principales.
- No sigue enlaces a otras carpetas y omite archivos en uso.
- De los duplicados siempre conserva al menos una copia, y lo comprueba justo antes de borrar.
- Si Windows no puede guardar algo en la papelera, lo bloquea en vez de borrarlo para siempre.

Limpieza, las cachés y compilaciones que elijas borrar en Qué borrar y las copias repetidas que elijas «borrar para siempre» no pasan por la papelera.

## Diferencias entre sistemas

| | Windows | Linux | macOS |
|---|---|---|---|
| Análisis rápido (índice NTFS, pide administrador) | Sí | No | No |
| Revisión diaria | Programador de tareas | systemd | launchd |
| Lista de programas | Registro | dpkg, rpm o pacman | Aplicaciones |

Los discos virtuales o de red no permiten el análisis rápido: la app los recorre con el normal.

En macOS, para medir también Correo, Safari y la papelera, da a la app **Acceso total al disco** en Privacidad y seguridad.

## Actualizaciones

Al abrirse, la app busca una versión nueva en los releases, comprueba su firma y se actualiza sola. Los archivos sin la firma del proyecto se rechazan.

## Compilar

Necesitas [Rust](https://rustup.rs), Node.js y los [requisitos de Tauri](https://tauri.app/start/prerequisites/).

```sh
cd src-tauri && cargo test && cd ..
npx @tauri-apps/cli@2 build
```

Para generar instaladores hace falta la clave de firma en `TAURI_SIGNING_PRIVATE_KEY` (en GitHub, un secreto del repositorio con ese nombre). Sin ella, añade `--no-bundle`.

Para publicar una versión, cambia `version` en `src-tauri/Cargo.toml` y sube una etiqueta `vX.Y.Z`. GitHub compila los tres sistemas y crea el release.

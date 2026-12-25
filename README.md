# torrent-tui

Cliente de torrents minimalista en terminal (TUI) basado en [librqbit](https://crates.io/crates/librqbit) y [ratatui](https://ratatui.rs). **Solo descarga**: no sube datos ni hace seeding. Admite varias descargas simultáneas en una sola sesión.

## Uso

```sh
cargo run --release -- [FUENTE...] [-o <DIRECTORIO>]
```

- `FUENTE`: cero o más rutas a archivos `.torrent` o enlaces `magnet:`. Sin argumentos se abre la interfaz vacía y se añaden desde ella.
- `-o`, `--output`: directorio de salida solo para esta ejecución (tiene prioridad sobre la configuración y no se guarda).

Ejemplos:

```sh
torrent-tui
torrent-tui debian.torrent otro.torrent -o ~/Descargas
torrent-tui "magnet:?xt=urn:btih:..."
```

## Teclas

| Tecla | Acción |
| --- | --- |
| `↑` / `↓` | Seleccionar torrent |
| `p` | Pausar / reanudar el seleccionado (o decidir, si está en "Ya existe") |
| `d` | Quitar de la lista (pide confirmación `y`/`n`; nunca borra archivos) |
| `m` | Añadir un enlace magnet (pegar y Enter) |
| `o` | Explorador de archivos para elegir un `.torrent` |
| `c` | Configuración (carpeta de descargas) |
| `q` / `Esc` | Salir (`Esc` cierra antes los diálogos) |
| `Ctrl+C` | Salir |

En el explorador: `↑`/`↓` mover, `Enter` abre la carpeta o añade el `.torrent`, `Backspace`/`←` sube a la carpeta superior, `Esc` cancela. Solo muestra carpetas y archivos `.torrent` (sin ocultos) y empieza en tu carpeta personal o en la última carpeta usada.

La tabla muestra nombre, estado, porcentaje, tamaño, velocidad y ETA; debajo, el detalle del torrent seleccionado (carpeta, peers, descargado/restante y archivos). La barra de estado muestra la velocidad total de descarga y avisos (por ejemplo, si el torrent ya estaba en la lista). Al terminar, cada torrent muestra "Completado" y se retira de la sesión (sin borrar los archivos).

## Archivos que ya existen

Si al añadir un torrent ya hay archivos con los mismos nombres en su carpeta, no se tocan: el torrent queda en "Ya existe" y se pregunta qué hacer.

- `y`: usarlos. Se conserva lo que coincida con el torrent y **se sobrescribe el resto**.
- `n`: quitar el torrent de la lista, sin tocar los archivos.
- `Esc`: decidirlo más tarde con `p`.

Los torrents que ya habían empezado a descargarse continúan sin preguntar. Los que estaban a medias en una lista guardada por una versión anterior preguntan una vez.

## Configuración

Se guarda en `config.toml` dentro del directorio de configuración del sistema (en macOS: `~/Library/Application Support/torrent-tui/config.toml`; en Linux: `~/.config/torrent-tui/config.toml`). Puedes cambiar ese directorio con la variable de entorno `TORRENT_TUI_CONFIG_DIR`.

```toml
download_dir = "/Users/yo/Downloads"
```

`download_dir` es la carpeta de las descargas nuevas (por defecto, tu carpeta de Descargas). Se edita con `c`: admite `~` inicial, crea la carpeta si no existe y muestra un error si no puede. El cambio solo afecta a los torrents que se añadan después.

## Lista de torrents

La lista se guarda automáticamente y se recupera al volver a abrir la aplicación:

- Los torrents a medias se vuelven a añadir; librqbit comprueba lo que ya hay en disco y continúa desde ahí. Si estaban en pausa, siguen en pausa.
- Los completados se muestran con su resumen, sin volver a la sesión (no se recalculan hashes ni se hace seeding).
- Se guarda una copia de cada `.torrent` añadido, así que puedes mover o borrar el original.
- Quitar un torrent con `d` lo elimina también de la lista guardada (los archivos descargados no se tocan).

Se guarda en `torrents.toml` y `torrents/` dentro del directorio de datos (en macOS: `~/Library/Application Support/torrent-tui/`; en Linux: `~/.local/share/torrent-tui/`). `TORRENT_TUI_CONFIG_DIR` también cambia esta ubicación.

En macOS y Linux estos archivos solo los puede leer tu usuario, porque los enlaces pueden incluir claves de trackers privados. Solo puede haber una instancia abierta por directorio de datos.

## Sin subida

La subida está desactivada con la feature `disable-upload` de librqbit (no se anuncian piezas ni se atienden peticiones), no se abre puerto de escucha y no hay API HTTP. La persistencia propia de librqbit tampoco se usa: la lista la guarda la aplicación (ver arriba).

Nota: al no subir, algunos peers pueden estrangularte (choke) o ignorarte, por lo que las descargas pueden ser más lentas que con un cliente normal.

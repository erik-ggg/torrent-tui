<div align="center">

# torrent-tui

**Descarga torrents sin salir de la terminal.**<br>
Rápido, ligero y solo de descarga: ni sube datos ni hace seeding.

[![Windows](https://github.com/erik-ggg/torrent-tui/actions/workflows/windows.yml/badge.svg?branch=master)](https://github.com/erik-ggg/torrent-tui/actions/workflows/windows.yml)
[![Versión](https://img.shields.io/github/v/release/erik-ggg/torrent-tui?label=versi%C3%B3n&color=39c5cf)](https://github.com/erik-ggg/torrent-tui/releases/latest)
[![Hecho con Rust](https://img.shields.io/badge/hecho%20con-Rust-e3b341?logo=rust&logoColor=white)](https://www.rust-lang.org)
![Plataformas](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-30363d)

[Instalación](#-instalación) · [Temas](#-temas) · [Uso](#-uso) · [Teclas](#%EF%B8%8F-teclas) · [Configuración](#%EF%B8%8F-configuración) · [Desarrollo](#%EF%B8%8F-desarrollo)

<img src="docs/captura.svg" alt="torrent-tui con el tema Neón y cuatro torrents: uno completado, dos descargando y uno en pausa" width="100%">

</div>

## ✨ Qué ofrece

- 🧲 **Magnets y archivos `.torrent`**, desde la línea de comandos o desde la propia interfaz, con explorador de archivos incluido.
- ⚡ **Varias descargas a la vez**, con gráfica de velocidad, ETA, peers y progreso por archivo.
- 🎨 **Nueve temas**, del neón al claro, con vista previa en vivo.
- 💾 **Continúa donde lo dejaste**: la lista se guarda sola y las descargas a medias se reanudan al volver a abrir.
- 🛡️ **No pisa tus archivos**: si algo con ese nombre ya existe, pregunta antes de tocarlo.
- 🔒 **Discreto**: no abre puertos, no tiene API HTTP y, en macOS y Linux, sus datos solo los puede leer tu usuario.
- 🪶 **Un único ejecutable** de unos 10 MB, sin nada más que instalar.

## 📦 Instalación

### Windows (64 bits)

1. Descarga el zip de la [**última versión**](https://github.com/erik-ggg/torrent-tui/releases/latest) y descomprímelo.
2. Ejecuta `torrent-tui.exe`, mejor desde Windows Terminal.

> [!NOTE]
> El ejecutable no está firmado, así que SmartScreen puede mostrar un aviso la primera vez.

### macOS y Linux

Con [Rust](https://rustup.rs) instalado:

```sh
cargo install --locked --git https://github.com/erik-ggg/torrent-tui
```

## 🎨 Temas

Pulsa <kbd>t</kbd> y muévete con <kbd>↑</kbd> <kbd>↓</kbd>: el tema se aplica al momento. <kbd>Enter</kbd> lo guarda y <kbd>Esc</kbd> vuelve al que tenías.

<div align="center">
<img src="docs/temas/selector.svg" alt="Selector de temas con vista previa en vivo" width="85%">
</div>

La captura de la portada es **Neón**. Estos son los demás:

<details open>
<summary><b>Galería</b></summary>
<br>

<table>
<tr>
<td align="center" width="50%"><img src="docs/temas/clasico.svg" alt="Tema Clásico"><br><b>Clásico</b></td>
<td align="center" width="50%"><img src="docs/temas/tokyo-night.svg" alt="Tema Tokyo Night"><br><b>Tokyo Night</b></td>
</tr>
<tr>
<td align="center" width="50%"><img src="docs/temas/dracula.svg" alt="Tema Dracula"><br><b>Dracula</b></td>
<td align="center" width="50%"><img src="docs/temas/catppuccin.svg" alt="Tema Catppuccin Mocha"><br><b>Catppuccin Mocha</b></td>
</tr>
<tr>
<td align="center" width="50%"><img src="docs/temas/nord.svg" alt="Tema Nord"><br><b>Nord</b></td>
<td align="center" width="50%"><img src="docs/temas/gruvbox.svg" alt="Tema Gruvbox"><br><b>Gruvbox</b></td>
</tr>
<tr>
<td align="center" width="50%"><img src="docs/temas/matrix.svg" alt="Tema Matrix"><br><b>Matrix</b></td>
<td align="center" width="50%"><img src="docs/temas/papel.svg" alt="Tema Papel"><br><b>Papel</b></td>
</tr>
</table>

</details>

El tema inicial es **Clásico**, que usa los colores de tu terminal. Si tu terminal no admite color de 24 bits, los demás se adaptan a 256 colores.

## 🚀 Uso

```sh
torrent-tui                                       # abre la interfaz
torrent-tui debian.torrent otro.torrent           # añade uno o varios archivos
torrent-tui "magnet:?xt=urn:btih:..."             # añade un magnet
torrent-tui debian.torrent -o ~/Descargas         # elige la carpeta para esta ejecución
```

`-o` (`--output`) tiene prioridad sobre la configuración y no se guarda.

## ⌨️ Teclas

| Tecla | Acción |
| :---: | --- |
| <kbd>↑</kbd> <kbd>↓</kbd> | Seleccionar torrent |
| <kbd>o</kbd> | Explorador de archivos para elegir un `.torrent` |
| <kbd>m</kbd> | Añadir un enlace magnet (pegar y <kbd>Enter</kbd>) |
| <kbd>p</kbd> | Pausar o reanudar (o decidir, si está en «Ya existe») |
| <kbd>d</kbd> | Quitar de la lista; pide confirmación y nunca borra lo descargado |
| <kbd>t</kbd> | Cambiar de tema |
| <kbd>c</kbd> | Configuración (carpeta de descargas) |
| <kbd>q</kbd> <kbd>Esc</kbd> | Salir (<kbd>Esc</kbd> cierra antes los diálogos) |

<details>
<summary><b>Teclas del explorador de archivos</b></summary>
<br>

| Tecla | Acción |
| :---: | --- |
| <kbd>↑</kbd> <kbd>↓</kbd> | Moverse |
| <kbd>Enter</kbd> | Abrir la carpeta o añadir el `.torrent` |
| <kbd>Backspace</kbd> <kbd>←</kbd> | Subir a la carpeta superior |
| <kbd>Esc</kbd> | Cancelar |

Solo muestra carpetas y archivos `.torrent`, sin ocultos. Empieza en tu carpeta personal o en la última que usaste.

</details>

## 🛡️ Tus archivos, a salvo

Si al añadir un torrent ya hay archivos con los mismos nombres en su carpeta, no se tocan hasta que decidas:

<div align="center">
<img src="docs/archivos-existentes.svg" alt="Aviso de torrent-tui antes de sobrescribir un archivo existente" width="85%">
</div>

- <kbd>y</kbd> **Usarlos.** Conserva lo que coincida con el torrent y **sobrescribe el resto**.
- <kbd>n</kbd> **Quitar el torrent**, sin tocar los archivos.
- <kbd>Esc</kbd> **Decidirlo luego** con <kbd>p</kbd>.

Las descargas que ya habían empezado continúan sin preguntar.

## ⚙️ Configuración

Se edita desde la interfaz y se guarda en `config.toml`:

```toml
download_dir = "/Users/yo/Downloads"
theme = "neon"
```

- **`download_dir`** (<kbd>c</kbd>): carpeta de las descargas nuevas; por defecto, tu carpeta de Descargas. Al editarla en la interfaz admite `~` al principio y se crea si no existe. No afecta a los torrents ya añadidos.
- **`theme`** (<kbd>t</kbd>): `clasico`, `neon`, `tokyo-night`, `dracula`, `catppuccin`, `nord`, `gruvbox`, `matrix` o `papel`.

<details>
<summary><b>Dónde se guarda todo</b></summary>
<br>

| | macOS | Linux |
| --- | --- | --- |
| Configuración | `~/Library/Application Support/torrent-tui/config.toml` | `~/.config/torrent-tui/config.toml` |
| Lista de torrents | `~/Library/Application Support/torrent-tui/` | `~/.local/share/torrent-tui/` |

La variable de entorno `TORRENT_TUI_CONFIG_DIR` cambia ambas ubicaciones.

- La lista está en `torrents.toml`, y en `torrents/` hay una copia de cada `.torrent` pendiente: puedes mover o borrar el original.
- Al reabrir, se comprueba lo que ya hay en disco y se continúa desde ahí. Lo que estaba en pausa sigue en pausa.
- Los torrents completados se muestran con su resumen, sin volver a comprobarlos.
- Solo puede haber una instancia abierta por directorio de datos.

</details>

## 🚫 Solo descarga

La subida está desactivada con la feature `disable-upload` de librqbit: no se anuncian piezas, no se atienden peticiones y no se abre ningún puerto de escucha. Al completarse, cada torrent se retira de la sesión sin borrar los archivos.

> [!IMPORTANT]
> Como no se sube nada, algunos peers pueden limitarte o ignorarte, y las descargas pueden ir más lentas que con un cliente normal.

## 🛠️ Desarrollo

```sh
cargo run -- [FUENTE...]
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

En cada push, GitHub Actions pasa los tests y clippy en Windows, compila el `.exe` y comprueba que arranca.

<details>
<summary><b>Publicar una versión</b></summary>
<br>

1. Cambia `version` en `Cargo.toml` y ejecuta `cargo check` para actualizar `Cargo.lock`.
2. Haz commit y push de los dos archivos.
3. Crea y sube la etiqueta con el mismo número:

   ```sh
   git tag v0.1.1 && git push origin v0.1.1
   ```

Si todo pasa y la etiqueta coincide con la versión, el zip de Windows se publica solo en [Releases](https://github.com/erik-ggg/torrent-tui/releases).

</details>

---

<div align="center">

Hecho con [librqbit](https://crates.io/crates/librqbit) y [ratatui](https://ratatui.rs).<br>
<sub>En las capturas: <i>Sintel</i>, <i>Big Buck Bunny</i>, <i>Cosmos Laundromat</i> y <i>Tears of Steel</i>, películas libres de <a href="https://studio.blender.org/films/">Blender Studio</a>.</sub>

</div>

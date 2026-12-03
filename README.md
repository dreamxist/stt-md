<div align="center">

# `stt-md`

**Graba tus reuniones y dicta en cualquier app. Transcribe en tu equipo. Deja Markdown.**

App de barra de menús para macOS (y, solo para reuniones, de bandeja en [Windows](#windows)) que convierte cada reunión en una nota Markdown con resumen, decisiones y tareas, y que además dicta texto donde esté el cursor. Whisper transcribe en local con Metal; el audio nunca sale del equipo. El resumen lo hace un modelo local (Ollama) o, si lo configuras, Gemini u otro proveedor compatible con OpenAI. Escribe en una carpeta de Markdown cualquiera o se integra con un vault estilo Obsidian.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.85+-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-000000?logo=apple&logoColor=white)](https://www.apple.com/macos/)
[![Windows](https://img.shields.io/badge/Windows-11%20x64-0078D4?logo=windows&logoColor=white)](#windows)
[![Audio local](https://img.shields.io/badge/audio-100%25%20local-success)](#privacidad)
[![Sin telemetría](https://img.shields.io/badge/sin-telemetr%C3%ADa-success)](#privacidad)

</div>

---

## Qué hace

- **Reuniones.** Graba el micrófono y el audio del sistema en pistas separadas (y, si quieres, la pantalla), transcribe cada pista con Whisper, pide un resumen estructurado y escribe la nota. Lo hace en segundo plano: apenas detienes una grabación puedes empezar la siguiente.
- **Dictado.** Una tecla, hablas, y el texto aparece en la app que está al frente, limpiado por un modelo de lenguaje o tal cual. Ver [Dictado](#dictado).
- **Nada se pierde.** Cada grabación vive en una cola desde su primer segundo hasta que su nota existe; si la app se cae o el Mac se apaga, la próxima apertura termina el trabajo.
- **Etiquetas que ya usas.** En modo Obsidian escanea el vault, le pasa al modelo la lista cerrada de etiquetas y enlaces que existen y descarta lo que invente.

## Privacidad

El audio de las reuniones y de los dictados se graba, se guarda y se transcribe en el Mac. Lo único que puede salir es **texto**: la transcripción, cuando el resumen o el pulido del dictado usan un proveedor en la nube (Gemini, OpenRouter, OpenAI…). Sin API key ni tabla `[llm]`, todo corre contra Ollama en local y nada sale del equipo.

Las API keys viven en el Llavero de macOS, nunca en `config.toml` ni en el log. La app no tiene telemetría; el único registro de uso es `usage.jsonl`, local, con los tokens y el costo de cada llamada a Gemini.

## Requisitos

- **macOS en Apple Silicon** (Whisper usa Metal). Algunas funciones piden una versión mínima: audio del sistema, macOS 13; aviso de reunión, macOS 14; grabar la pantalla, macOS 15. En versiones anteriores esas funciones quedan apagadas y el resto funciona.
- **Un modelo de Whisper en formato GGML** para las reuniones:
  ```bash
  mkdir -p "$HOME/Library/Application Support/stt-md/models"
  curl -L -o "$HOME/Library/Application Support/stt-md/models/ggml-large-v3-turbo.bin" \
    https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin
  ```
  El dictado prefiere uno más liviano (`make dictation-model`); sin él, usa este.
- **Un modelo de lenguaje para resumir**, al menos uno de:
  - [Ollama](https://ollama.com) en local: `brew install ollama && ollama pull qwen2.5:7b`. Un 7B resume aceptable; con 18 GB de RAM no conviene subir a 14B con contexto de 32K.
  - Una API key de Gemini, pegada desde el menú **Resumen** o la ventana.
  - Cualquier proveedor compatible con OpenAI, ver [Otros proveedores](#otros-proveedores-de-modelo-de-lenguaje).

  Sin ninguno, la nota igual se escribe, solo con la transcripción.
- **Rust 1.85+** para compilar (el crate usa edition 2024).

## Instalación

```bash
git clone https://github.com/dreamxist/stt-md
cd stt-md
make install
```

`make install` compila en release, arma el bundle, lo firma, cierra la app si está abierta (lo que estuviera grabando queda en cola), reemplaza `/Applications/stt-md.app` y la vuelve a abrir. Borra el bundle de `dist/` para que Spotlight muestre una sola stt-md. La app no deja correr dos copias a la vez.

**Firma y permisos.** macOS ata los permisos (micrófono, Grabación de pantalla para el audio del sistema, Accesibilidad, Monitoreo de entrada) a la firma de la app. El `Makefile` firma con la primera identidad «Apple Development» del Llavero, así los permisos sobreviven a cada compilación; se puede forzar otra con `SIGN_IDENTITY=…`. Sin identidad firma ad hoc, y entonces hay que volver a conceder los permisos tras cada build.

Otros objetivos: `make build` (solo el bundle en `dist/`), `make run`, `make test`, `make check`, `make clean`.

**Abrir al iniciar sesión:**

```bash
osascript -e 'tell application "System Events" to make login item at end \
  with properties {path:"/Applications/stt-md.app", hidden:true}'
```

Para quitarlo: `osascript -e 'tell application "System Events" to delete login item "stt-md"'`.

## Windows

Hay una versión para Windows 11 de 64 bits que hace las reuniones: graba el micrófono y lo que suena en el PC, transcribe en el equipo y escribe la nota. El dictado, la grabación de pantalla, el aviso de reunión y el calendario son del Mac y no aparecen en Windows.

### Instalarla

1. Baja `stt-md-<versión>-setup.exe` de la última versión en [Releases](https://github.com/dreamxist/stt-md/releases/latest).
2. Ábrelo. Windows va a mostrar «Windows protegió su PC»: haz click en **Más información** y después en **Ejecutar de todas formas**. Sale porque el instalador no está firmado; firmarlo cuesta un certificado que este proyecto no paga, y el aviso es el mismo para cualquier programa sin firma.
3. El instalador no pide permisos de administrador: deja la app en tu usuario, agrega stt-md al menú Inicio y, al final, ofrece abrirla al iniciar sesión (se cambia después en Configuración).

La primera vez que abre, la ventana baja el modelo de Whisper (unos 575 MB, con la barra de progreso a la vista; si se corta, **Reintentar** sigue desde cero sin dejar un archivo a medias) y pide la API key de Gemini, que queda en el Administrador de credenciales de Windows. Mientras el modelo no esté, el botón de grabar queda apagado.

stt-md vive en la bandeja, junto al reloj (puede quedar escondida bajo la flecha `^`; arrástrala afuera para tenerla a mano). Un click abre el menú: **Empezar reunión**, **Detener**, la ventana. El atajo es `Ctrl+Alt+Shift+R`. Las notas caen en `Documentos\stt-md-notes`.

Para desinstalarla: Configuración de Windows → Aplicaciones → stt-md. Tus notas, grabaciones y configuración quedan en su lugar.

### Qué funciona y qué no

| | Windows | Diferencia con el Mac |
|---|---|---|
| Micrófono y audio del PC | Sí | El audio del PC sale de la salida por defecto (loopback de WASAPI); si cambias de audífonos a parlantes en plena reunión, la grabación sigue en la salida que había al empezar |
| Transcripción | Sí, en la CPU | Más lenta que en el Mac: una hora de reunión puede tardar varios minutos. Usa el modelo `q5_0`, más liviano |
| Resumen | Gemini, Ollama u otro proveedor | Igual |
| Nada se pierde (cola) | Sí | Igual |
| Evitar que el PC se suspenda grabando | Sí | Igual |
| Abrir al iniciar sesión | Sí, en Configuración | |
| Notificaciones | Sí | Aparecen a nombre de PowerShell |
| Sonidos al empezar y detener | No | |
| Dictado, pantalla, aviso de reunión, calendario | No | |

### Si algo falla

Todo lo de la app está en `%APPDATA%\stt-md` (pega eso en la barra del Explorador): `config.toml`, `recordings\`, `queue\`, `models\` y `stt-md.log`. Para mandar el registro, abre el menú de la bandeja → Ajustes → **Ver registro**, o adjunta `%APPDATA%\stt-md\stt-md.log` tal cual. No trae audio ni la API key.

Para probar todo el camino sin el menú, desde PowerShell:

```powershell
& "$env:LOCALAPPDATA\Programs\stt-md\stt-md.exe" --selftest 20
```

Graba 20 segundos (pon algo a sonar para probar el audio del PC), transcribe, resume y escribe una nota real. Lo que imprime queda además en `%APPDATA%\stt-md\selftest.log`, que es el archivo para mandar si falla.

### Compilarla

En Windows 11 x64, con [Rust](https://rustup.rs), las Build Tools de Visual Studio (C++), [CMake](https://cmake.org) y [LLVM](https://github.com/llvm/llvm-project/releases) (bindgen lee los headers de whisper.cpp con libclang):

```powershell
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
cargo build --release --bin stt-md
```

El runtime de C queda dentro del `.exe` (`.cargo/config.toml`), así que corre en un PC sin el redistribuible de Visual C++. El instalador se arma con [NSIS](https://nsis.sourceforge.io): `makensis /DVERSION=0.6.0 /DEXE=<ruta absoluta a stt-md.exe> installer\stt-md.nsi`. El workflow de GitHub Actions hace todo esto en cada push y publica el instalador al empujar un tag `v*`.

## Uso

1. Pulsa el atajo (`⌃⌥⌘R` por defecto) o **Empezar reunión** en el menú. El ícono de la barra muestra un punto mientras graba.
2. Habla. El menú y la ventana muestran el reloj y si se está grabando el audio del sistema.
3. Pulsa el atajo otra vez o **Detener**. La nota se arma en segundo plano y el menú muestra la etapa y el porcentaje:
   - cada pista se filtra y se remuestrea a 16 kHz;
   - Whisper transcribe el micrófono y el sistema por separado, y descarta el eco del parlante que se cuela en el micrófono;
   - en modo Obsidian se escanea el vault en busca de etiquetas y enlaces;
   - el modelo de lenguaje devuelve un resumen en JSON, con el evento del calendario como pista si había uno;
   - se descartan las etiquetas y enlaces que no existen en el vault.
4. La nota queda en `meetings_dir` (o en `output_dir` en modo simple) y, en modo Obsidian, se agrega un enlace a la daily del día.
5. Llega la notificación «Reunión guardada» y la nota aparece en **Abrir última nota**.

Transcribir una llamada de una hora toma unos 4 a 5 minutos en un M3 Pro. Una reunión que falla al procesarse queda en **⚠ Sin procesar** con «Reintentar»; si falla el resumen, igual se escribe la nota con la transcripción completa.

### El menú

```
 barra de menús:  …  [ícono stt-md]  …
                         │ clic
                         ▼
 ┌─────────────────────────────────────────────────┐
 │ ● Grabando 12:34 (mic + sistema)                │
 │ Detener                                  ⌃⌥⌘R  │
 │ Modo: Solo audio                              ▸ │
 │ ─────────────────────────────────────────────── │
 │ Abrir última nota: Planificación de la semana   │
 │ Notas recientes                               ▸ │
 │ ⚠ Sin procesar (1)                            ▸ │
 │ ─────────────────────────────────────────────── │
 │ Abrir ventana de stt-md                         │
 │ Resumen                                       ▸ │
 │ Ajustes                                       ▸ │
 │ ─────────────────────────────────────────────── │
 │ Salir                                           │
 └─────────────────────────────────────────────────┘
```

**Resumen** dice qué modelo resume, el gasto de Gemini del mes y permite pegar o quitar la API key. **Ajustes** abre `config.toml`, la carpeta de notas, la de grabaciones y el log. Si el ícono no aparece con la barra llena, puede estar escondido por una app como Ice o Bartender; `lsappinfo list | grep -A6 stt-md` confirma que la app corre (`type="UIElement"`).

## La ventana

Además del menú, stt-md tiene una ventana de escritorio (860×600, con barra lateral) desde la que se hace todo lo que hace el menú:

- **Inicio:** el botón de grabar al centro, el modo (Solo audio / Audio + pantalla), el atajo global, el reloj y el nivel del micrófono en vivo.
- **Notas:** todo el historial, de la más nueva a la más antigua, con un buscador que cubre todas las notas (también las que están en la carpeta de notas y no en el historial reciente); cada fila tiene título, fecha, duración y la primera línea del resumen. A la derecha, el resumen y botones para abrir la nota, mostrarla en su carpeta y mostrar la grabación.
- **Grabaciones:** cuánto ocupa la carpeta y la lista de grabaciones: fecha, duración, tamaño, si es audio o audio + pantalla y la nota que salió de ella, con botones para mostrarla en Finder y abrir la nota. Desde la ventana no se borra nada. También lo que está en proceso y las reuniones sin procesar, con «Reintentar».
- **Resumen y gasto:** el modelo que resume, la API key y el gasto del mes.
- **Configuración:** filas agrupadas para el modo de captura, la API key, los permisos de macOS (micrófono, Accesibilidad y Monitoreo de entrada, cada uno con su estado y un botón que abre el panel de Ajustes del Sistema que corresponde), la carpeta de notas, `config.toml` y el log.
- **Dictado:** el modo activo, el atajo, el vocabulario y el historial de dictados, del más nuevo al más antiguo, con buscador y botones «Copiar» y «Pegar de nuevo» en cada uno. Ver [Dictado](#dictado).

Cómo se comporta:

- **Abrirla:** «Abrir ventana de stt-md» en el menú, `stt-md show` desde una terminal, o abrir stt-md otra vez desde Spotlight, Finder o el Launchpad mientras ya está corriendo. Se abre centrada en la pantalla donde está el puntero, con el tamaño que tenía la última vez, y deja una línea `window opened: …` en el log con su posición final.
- **Mientras está abierta** la app aparece en el Dock y en Cmd-Tab. Al cerrarla (botón rojo o ⌘W) vuelve a vivir solo en la menubar; la grabación y la cola siguen igual.
- **Al iniciar sesión no se abre:** el arranque automático deja solo el ícono de la menubar.
- **Salir** desde la ventana (o con ⌘Q) hace lo mismo que «Salir» en el menú: lo que se esté grabando queda en cola.
- **Teclado:** ⌘1 a ⌘6 cambian de sección y ⌘F busca en las notas, o en los dictados si se está en Dictado.

Con `recording_pill = true` en `config.toml`, mientras se graba con la ventana cerrada aparece una píldora flotante, siempre encima, con el reloj, el nivel y un botón para detener; doble clic en ella abre la ventana.

La ventana usa la paleta ZUPAL (Cal, Bruma, Piedra, Liquen, Niebla, Ceniza, Grafito) y son páginas HTML (`src/app/ui/index.html`, `pill.html` y la cápsula del dictado, `dictation.html`) dentro del WebKit del sistema. Inter Tight y Geist Mono van dentro de la app (`assets/fonts`, recortadas al alfabeto latino), así que se ve igual en un Mac que no las tiene instaladas.

La ventana y la píldora siguen la apariencia de macOS y cambian en vivo con ella. El tema oscuro es la misma paleta invertida: fondo Grafito, texto Cal, superficies y líneas derivadas de Grafito, y el botón principal en Cal con texto Grafito.

### El ícono

El ícono es un anillo de una sola línea con una onda que se convierte en líneas de texto y el punto Niebla, sobre una ficha Cal. El original es `assets/icon.svg`; `AppIcon.icns`, `icon.png` e `icon-256.png` salen de él. El glifo de la menubar es `assets/tray.svg` (`tray.png`, 36 px), cargado como imagen plantilla para que macOS lo pinte según el tema.

## Configuración

En la primera apertura se crea `~/Library/Application Support/stt-md/config.toml`. Los cambios valen desde la próxima reunión sin reabrir la app (menú → Ajustes → Editar configuración…); un archivo que no se puede leer deja la configuración anterior y lo avisa. Algunas claves se leen solo al abrir la app: `hotkey` y `dictation.key`.

Hay dos modos de salida.

### Modo `simple` (el de una instalación nueva)

Markdown plano en una carpeta. No necesita Obsidian; sirve cualquier editor de Markdown.

```toml
output_mode = "simple"
output_dir = "/Users/<tú>/Documents/stt-md-notes"

ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"

# Opcional: vocabulario para que Whisper escriba bien nombres y jerga.
# whisper_initial_prompt = "Reunión de MiEmpresa: ProyectoX, Kubernetes, Ana, Joaquín."
```

En este modo el modelo elige las etiquetas libremente (hasta 4, en minúsculas y kebab-case) y no se toca ninguna daily:

```
~/Documents/stt-md-notes/
├── 2026-04-27-1430-standup-del-equipo.md
├── 2026-04-27-1605-1on1-juan.md
└── 2026-04-28-0930-planificacion.md
```

### Modo `obsidian`

Escanea el vault, escribe la nota dentro y agrega un enlace a la daily del día bajo `## 🤖 Agent Log`.

```toml
output_mode = "obsidian"
vault_root = "/Users/<tú>/ruta/a/tu-vault"

# Dónde caen las notas y qué daily recibe el enlace, relativo al vault.
# Marcadores: {year} {month} {week} (ISO, 2 dígitos) {date}. Estos son los
# valores por defecto; ajústalos a tu vault:
meetings_dir = "2-calendar/{year}/{month}/meetings"
daily_note = "2-calendar/{year}/{month}/{date}.md"

# Opcional: carpeta cuyas subcarpetas (hasta 2 niveles) son tus áreas. El
# modelo asigna cada reunión a una de ellas (lista cerrada) y queda como
# `area:` en el frontmatter.
# areas_dir = "areas"

# Opcional: si la daily no existe, se crea desde esta plantilla (acepta
# {{date:YYYY-MM-DD}} y {{date:dddd}}) en vez de un esqueleto mínimo.
# daily_template = "_templates/daily.md"

# Opcional: si el vault es un repo git con remoto, cada reunión se commitea
# (la nota y su daily, nada más) y se pushea, como hace la app del iPhone.
# Si el remoto avanzó, rebasea una vez y vuelve a pushear; si igual falla,
# el commit queda local y llega una notificación.
# vault_git = true
```

El vault se escanea cada vez que se detiene una grabación. Las etiquetas y enlaces que el modelo invente (los que no están en el vault) se descartan: el vault manda y la respuesta del modelo se trata como entrada no confiable.

### El modelo que resume

Sin tabla `[llm]`, la cadena es: `summary_model` si está, o Gemini (`gemini-3.8-flash`) si hay API key; después `ollama_model`; y si todo falla, una nota solo con la transcripción. El frontmatter de cada nota dice qué modelo la resumió (`summary_model:`).

```toml
summary_model = "gemini-3.8-flash"   # opcional
```

La key de Gemini se pega desde el menú **Resumen** o desde la ventana y queda en el Llavero; también se lee de `GEMINI_API_KEY`. Cada llamada queda en `usage.jsonl` con sus tokens y su costo, y el menú muestra «Gasto Gemini <mes>». Para otro proveedor (OpenRouter, OpenAI, xAI, DeepSeek, Claude, Ollama por su API compatible), ver [Otros proveedores](#otros-proveedores-de-modelo-de-lenguaje).

`resummarize` rehace solo el resumen de una nota existente, sin volver a transcribir (ver [Herramientas de línea de comandos](#herramientas-de-línea-de-comandos)).

### Aviso de reunión

Si se te olvida grabar, stt-md avisa de dos formas:

- **Una app de reuniones toma el micrófono** mientras stt-md está quieto: llega «¿Reunión en curso?». Usa los objetos de proceso de CoreAudio (macOS 14+, sin permisos extra) contra una lista de apps: Zoom, Teams, Webex, Slack, Discord, FaceTime, WhatsApp y los navegadores principales (para Meet y similares). Como es una lista cerrada, las apps de dictado no lo disparan. Una app que toma el micrófono y además reproduce audio unos segundos es una llamada y avisa al tiro; una que solo graba (un audio de WhatsApp) tiene que sostener el micrófono 45 s. Cortes cortos (menos de 30 s, cambios de dispositivo) no cuentan como reunión nueva. Avisa una vez por reunión y nunca mientras se graba.
- **Empieza un evento del calendario** que parece reunión: llega «¿Grabo?». Lee los calendarios de macOS por EventKit (Google aparece si la cuenta está en Ajustes → Cuentas de Internet). El permiso se pide una vez; si se niega, no avisa.

Con acceso al calendario, el evento que está en curso al empezar a grabar acompaña a la grabación: el modelo recibe su título como pista y la nota lo guarda como `event:`.

```toml
meeting_reminder = true   # por defecto; false lo apaga
# Reemplaza la lista de apps (prefijos de bundle ID en minúsculas):
# meeting_reminder_apps = ["us.zoom.xos", "com.google.chrome"]
```

### Atajo, línea de comandos y automatización

```toml
hotkey = "ctrl+alt+cmd+r"   # por defecto; "" lo apaga. Se lee al abrir la app.
```

El atajo empieza y detiene una grabación desde cualquier app. Lo mismo se puede hacer desde una terminal, Raycast, Atajos o un Stream Deck con el propio binario de la app, que le habla a la instancia abierta por un socket Unix:

```bash
/Applications/stt-md.app/Contents/MacOS/stt-md toggle          # o: start | stop
/Applications/stt-md.app/Contents/MacOS/stt-md start --video   # esta reunión con pantalla (--audio: sin)
/Applications/stt-md.app/Contents/MacOS/stt-md status          # JSON: grabación, cola, etapa
/Applications/stt-md.app/Contents/MacOS/stt-md quit            # lo que estaba grabando queda en cola
/Applications/stt-md.app/Contents/MacOS/stt-md show            # abre la ventana o la trae al frente
/Applications/stt-md.app/Contents/MacOS/stt-md help
```

### Audio + video (macOS 15+)

Menú → **Modo** elige qué captura una grabación: **Solo audio** (el valor por defecto) o **Audio + video (pantalla)**. La elección se recuerda; `start --video` y `start --audio` la cambian para una sola grabación.

Con video, la pantalla principal se graba a `<ts>.mp4` junto a los WAV: HEVC codificado por el motor de medios del Mac (`SCRecordingOutput` de ScreenCaptureKit, sin ffmpeg), hasta 1920 px de ancho y 5 fps. Al armar la nota se mezclan las pistas de micrófono y sistema, se codifican a AAC y se agregan al mp4 sin recodificar la imagen. El archivo se mueve junto a la nota: a `<meetings_dir>/attachments/` en modo Obsidian, incrustado con `![[…]]` bajo `## Video`; a `output_dir` en modo simple, enlazado desde la nota. Un minuto de pantalla pesa entre 3 y 7 MB según cuánto se mueva. Usa el mismo permiso de Grabación de pantalla que el audio del sistema; no toca la cámara.

### Cortes automáticos y limpieza

```toml
auto_stop_silence_min = 15   # por defecto; 0 lo apaga
# keep_recordings_days = 30  # por defecto se guardan todos los WAV
# recording_pill = true      # por defecto false: píldora flotante al grabar con la ventana cerrada
```

Una grabación sin voz en ninguna pista durante `auto_stop_silence_min` minutos se detiene sola y se procesa; la duración termina en la última voz. Antes llega un aviso, a los 5 minutos. `keep_recordings_days` borra los WAV viejos (una hora de reunión pesa unos 500 MB); lo que todavía espera convertirse en nota nunca se borra.

### Nada se pierde

Cada grabación es un archivo pequeño en `queue/` desde su primer segundo hasta que su nota existe. Si la app se cae, el Mac se queda sin batería o se sale a mitad de una reunión, la próxima apertura la encuentra y termina el trabajo (el encabezado del WAV se actualiza cada 5 s, así que se pierden a lo más los últimos segundos).

## Dictado

Además de grabar reuniones, stt-md dicta en cualquier app: se pulsa una tecla, se habla, y el texto aparece donde está el cursor. Es independiente de las reuniones: usa solo el micrófono, no crea ninguna nota y se puede dictar mientras se graba una reunión sin tocarla.

### El atajo

Por defecto es la tecla **⌘ derecha, sola**:

- **Un toque** (menos de 300 ms) empieza a escuchar; otro toque termina.
- **Mantenerla** es pulsar para hablar: se dicta mientras está abajo y termina al soltarla.
- **Esc** cancela y descarta lo dicho.
- ⌘ derecha junto con otra tecla (⌘C, ⌘Tab, ⌘ + clic) sigue siendo un atajo normal y no dicta nada. La ⌘ izquierda nunca dicta.

Al bajar la tecla aparece una cápsula flotante y suena el aviso, sin esperar. Cuelga arriba al centro de la pantalla que tiene el teclado, justo bajo el notch o la barra de menús, pequeña (unos 170 × 34 pt): una cápsula ovalada, Cal en modo claro y Grafito en oscuro, con borde fino y sombra suave. Mientras escucha muestra la voz como barras que se mueven con ella y el reloj (la altura de las barras se ajusta sola al micrófono y a la voz: el ruido de la sala queda plano y una voz normal llena casi toda la altura; es solo para la vista, el audio grabado no se toca); al soltar dice «transcribiendo…», luego «puliendo…», y se desvanece cuando el texto está pegado. No recibe clics ni toma el foco, así que el cursor se queda en la app donde se va a pegar.

- Si la tecla resulta ser parte de un atajo (⌘C, ⌘ + clic), la cápsula se va al instante y sin sonido de cierre; el aviso de inicio ya sonó. Quien use mucho la ⌘ derecha para atajos puede retrasar cápsula y sonido con `announce_ms` (por ejemplo 220) y no verlos en un atajo normal.
- Con **«Ver lo dictado mientras se pule»** (sección «Dictado», o `show_raw_in_pill = true`) la cápsula crece y muestra la transcripción apenas está lista, mientras el modelo de lenguaje la limpia. Se sigue pegando solo el texto pulido.
- El modelo de voz se carga al abrir la app (`preload_model`), para que el primer dictado no lo espere; sigue soltándose tras `unload_after_min` sin dictar, y entonces se vuelve a cargar mientras se habla.

Un dictado olvidado se corta solo a los 10 minutos (`max_secs`).

### Qué hace con lo dictado

1. Whisper transcribe en local, con Metal. El modelo queda cargado en memoria entre dictados (se suelta tras 15 minutos sin usarlo) y empieza a transcribir mientras todavía se está hablando: un dictado largo se corta en las pausas en trozos de hasta 28 s, y al soltar la tecla solo falta el último.
2. Según el **modo**:
   - `super` (por defecto): un modelo de lenguaje limpia el texto. Conserva las palabras y el español de Chile, corrige puntuación, mayúsculas y tildes, quita muletillas y falsos comienzos, no agrega nada, y adapta el formato a la app que está al frente (más corto y sin formato en un chat, con párrafos y listas en un editor, texto plano en una terminal). Recibe el nombre de la app y el título de la ventana; con `selected_text_context = true`, también el texto seleccionado. Usa Gemini si hay API key y, si no hay o falla, el modelo local de Ollama (u [otro proveedor](#otros-proveedores-de-modelo-de-lenguaje)); si los dos fallan se pega la transcripción tal cual y se avisa.
   - `voz`: la transcripción tal cual, sin modelo de lenguaje.
   - Se pueden definir más modos en `config.toml`, cada uno con sus instrucciones.
3. Se aplican los **reemplazos** (palabra completa, sin distinguir mayúsculas).
4. El texto se pone en el portapapeles, se envía ⌘V a la app que está al frente y se devuelve al portapapeles lo que tenía antes. Sin el permiso de Accesibilidad no se puede enviar ⌘V: el texto queda en el portapapeles y una notificación lo dice.

Cada dictado queda en el historial (`dictation/history.jsonl` en la carpeta de datos de la app, junto a `config.toml`): el texto pegado, la transcripción original, el modo, la app, la duración y la hora. Se guarda antes de intentar pegar, así que un pegado que falla nunca pierde el texto. El audio de cada dictado se guarda en `dictation/audio/` durante 7 días (`keep_audio_days`; con 0 no se guarda).

Cada dictado deja en `stt-md.log` una línea `clave=valor` con sus tiempos (`grep "dictation timing" stt-md.log`):

```
[stt-md] dictation timing: record=31.20s transcribe=1.84s polish=1.21s paste=0.03s total=3.10s peak_level=0.0612 tail_audio=9.3s tail_decode=1.80s early_pieces=1 model_load=0.00s whisper=ggml-large-v3-turbo-q5_0.bin llm=gemini-3.8-flash thinking=low reasoned=true mode=super result=pasted app=Slack
```

- `record`: cuánto estuvo abierto el micrófono.
- `transcribe`: desde que se suelta la tecla hasta tener la transcripción.
- `polish`: lo que tardó el modelo de lenguaje (0 en modo `voz`).
- `paste`: escribir el portapapeles y enviar ⌘V.
- `total`: desde que se suelta la tecla hasta que ⌘V sale.
- `peak_level`: lo más fuerte que oyó el micrófono (RMS, de 0 a 1). Cerca de 0 significa que no oyó nada, se haya dicho lo que se haya dicho; una voz normal anda entre 0,01 y 0,2.
- `tail_audio` / `tail_decode`: los segundos de audio que quedaban por transcribir al soltar y lo que tardaron; `early_pieces`: trozos transcritos mientras se hablaba; `model_load`: carga del modelo, si hizo falta.

El arranque y la cápsula dejan sus propias líneas (`grep "dictation start\|dictation sound\|dictation pill" stt-md.log`):

```
[stt-md] dictation start: key_to_pill=4ms
[stt-md] dictation sound: key_to_sound=22ms
[stt-md] dictation start: mic_open=38ms key_to_listening=44ms
[stt-md] dictation pill: levels_sent=612
[stt-md] dictation pill: levels_received=612 frames_drawn=608
```

- `key_to_pill` / `key_to_sound`: desde que baja la tecla hasta que se pidió mostrar la cápsula y hasta que el sonido empezó (el sonido va en su propio hilo, para no retrasar el micrófono). `mic_open`: lo que tardó en abrirse el micrófono.
- `levels_sent`: niveles que la app le mandó a la cápsula (uno por cuadro, unos 60 por segundo como máximo). `levels_received` y `frames_drawn` los cuenta la propia cápsula: si la app manda y la cápsula no recibe o no dibuja, el problema está en la vista web; si `levels_sent` es bajo, el reloj de la app se está frenando.

### Configuración del dictado

Todo vive en la tabla `[dictation]` de `config.toml`; estos son los valores por defecto:

```toml
[dictation]
enabled = true
key = "right_cmd"            # right_cmd, left_cmd, right_option, left_option, right_shift,
                             # left_shift, right_control, left_control, fn. Se lee al abrir la app.
tap_ms = 300                 # más corto que esto es un toque; más largo, pulsar para hablar
chord_ms = 1500              # otra tecla antes de esto lo vuelve un atajo normal y descarta el dictado
mode = "super"               # el modo por defecto; el elegido en la ventana tiene prioridad
whisper_model_filename = "ggml-large-v3-turbo-q5_0.bin"   # si no está, se usa el de las reuniones
unload_after_min = 15        # el modelo se suelta tras este tiempo sin dictar
keep_audio_days = 7
llm_timeout_secs = 12        # cuánto se espera a cada modelo antes de pasar al siguiente
selected_text_context = false
restore_clipboard_ms = 400   # cuánto se espera tras ⌘V antes de devolver el portapapeles
max_secs = 600
sounds = true
announce_ms = 0              # cuánto esperan la cápsula y el sonido tras bajar la tecla
preload_model = true         # cargar el modelo de voz al abrir la app
show_raw_in_pill = false     # ver la transcripción en la cápsula mientras se pule
vocabulary = ["Zorzal", "ñandú-cli"]

[[dictation.replacements]]
original = "sorsal"
with = "Zorzal"

[dictation.modes.correo]     # un modo propio; `super` y `voz` existen siempre
llm = true
prompt = "Redacta lo dictado como un correo breve y cordial, sin agregar información."
```

- `llm_model = "…"` usa para pulir un modelo distinto del que resume las reuniones.
- El **vocabulario** se le pasa a Whisper como prompt inicial y al modelo de lenguaje, para que escriban esos términos así.
- El modelo de voz por defecto para dictar es `ggml-large-v3-turbo-q5_0.bin`: `large-v3-turbo` cuantizado a 5 bits (unos 570 MB, un tercio del de las reuniones). Turbo es el Whisper más rápido que todavía escribe bien el español; cuantizado carga más rápido después de descargarse por inactividad y ocupa menos memoria mientras espera. `small` y `base` son más rápidos, pero se equivocan demasiado en español como para pegar sin leer. Se descarga con:

  ```bash
  make dictation-model
  ```

  Mientras ese archivo no exista, se dicta con el modelo de las reuniones; la sección «Dictado» dice cuál está en uso y si falta descargar el otro, y la línea de tiempos lo trae en `whisper=`. Para probar otro: `make dictation-model DICTATION_MODEL=ggml-small-q5_1.bin` y `whisper_model_filename` en `[dictation]`.

### Otros proveedores de modelo de lenguaje

Por defecto se usa Gemini si hay API key (o `summary_model`), con el modelo local de Ollama de respaldo. Para usar otro proveedor, tanto para pulir los dictados como para resumir las reuniones, se agrega una tabla `[llm]`:

```toml
[llm]
provider = "openai_compatible"            # o "gemini"
base_url = "https://openrouter.ai/api/v1"
model = "deepseek/deepseek-chat"

[llm.fallback]                             # opcional, uno solo
provider = "gemini"
model = "gemini-3.8-flash"
```

`openai_compatible` es un solo cliente para cualquier API de chat-completions; cambia la `base_url`:

| Proveedor | `base_url` |
|---|---|
| OpenRouter (incluye DeepSeek, Qwen, Kimi, GLM) | `https://openrouter.ai/api/v1` |
| OpenAI | `https://api.openai.com/v1` (la que se usa si se omite) |
| xAI Grok | `https://api.x.ai/v1` |
| DeepSeek | `https://api.deepseek.com/v1` |
| Claude, por el endpoint compatible de Anthropic | `https://api.anthropic.com/v1` |
| Ollama local | `http://localhost:11434/v1` (sin key) |

- Con `[llm]`, se usa ese modelo y su respaldo, nada más; `summary_model`, `ollama_model` y `ollama_url` solo cuentan cuando no hay `[llm]`.
- `dictation.llm_model` cambia solo el modelo con que se pulen los dictados, en el mismo proveedor; para otro proveedor, ver [Un modelo distinto para dictar](#un-modelo-distinto-para-dictar).
- **Las API keys nunca van en `config.toml` ni en el log.** Viven en el Llavero de macOS, una por proveedor (el nombre es el host de la `base_url`, o `name = "…"` en la tabla). En la ventana (Resumen y gasto, o Configuración) solo se puede pegar o quitar la key del proveedor elegido; al pegarla se prueba con una pregunta mínima al modelo configurado.
- La línea de gasto del mes sigue siendo solo la de Gemini.

### Un modelo distinto para dictar

Los dictados pueden pulirse con un proveedor y las reuniones resumirse con otro. La tabla `[dictation.llm]` tiene la misma forma que `[llm]` y solo la lee el dictado:

```toml
# Las reuniones se siguen resumiendo con Gemini.
[llm]
provider = "gemini"
model = "gemini-3.8-flash"

# Los dictados se pulen con un modelo de OpenRouter.
[dictation.llm]
provider = "openai_compatible"
base_url = "https://openrouter.ai/api/v1"
model = "fabricante/modelo"            # el identificador tal como aparece en openrouter.ai/models

[dictation.llm.fallback]               # opcional: si OpenRouter falla, antes de pegar la transcripción
provider = "gemini"
model = "gemini-3.8-flash"
```

- **Precedencia para dictar:** `[dictation.llm]`, si está; si no, `[llm]`; si no, las claves de siempre (`summary_model`, `ollama_model`). Con `[dictation.llm]` no se lee `dictation.llm_model`. Las reuniones nunca leen `[dictation.llm]`.
- **Desde la ventana:** en «Dictado → Modelo que pule» se elige Gemini Flash u OpenRouter, se escribe el modelo (o se elige de la lista) y «Usar» lo escribe en `[dictation.llm]` de `config.toml`, sin tocar el resto del archivo ni sus comentarios. Ahí mismo se pega o se quita la API key de ese proveedor (va al Llavero) y «Probar» pule un dictado de muestra y muestra la respuesta y cuánto tardó.
- **La lista de OpenRouter** no está escrita en el programa: se lee de su lista pública de modelos al abrir la ventana, y se ofrecen los más nuevos de DeepSeek, Qwen, Kimi (Moonshot) y GLM (Z.ai) que pueden responder sin razonar. Si no se puede leer, queda el campo de texto. Cualquier otro modelo de OpenRouter se puede escribir a mano.
- **Modelos que razonan:** para dictar, a OpenRouter se le pide responder sin razonamiento (`reasoning: {effort: "none", exclude: true}`); si el modelo no lo permite, se le pide al menos dejarlo fuera de la respuesta, y la ventana avisa que ese modelo es lento para dictar. A otros proveedores no se les envía ese parámetro. Venga de donde venga, el razonamiento nunca se pega: se descartan los campos de razonamiento y los bloques `<think>…</think>` de la respuesta, y una respuesta que solo trae razonamiento cuenta como fallo (se pega la transcripción).
- **Gemini** no deja apagar el razonamiento en los modelos de la serie 3, así que para dictar se le pide el nivel más bajo que el modelo acepte: `MINIMAL`, y si lo rechaza, `LOW` (es el caso de `gemini-3.8-flash`, según su documentación). Además se limita la salida, razonamiento incluido, a 768 tokens más 2 por carácter dictado; una respuesta cortada por ese límite cuenta como fallo. Los resúmenes de reuniones van como siempre, sin ninguno de los dos ajustes. El nivel usado queda en el log como `thinking=`, y `grep "gemini dictation" stt-md.log` muestra los tokens de entrada, salida y razonamiento de cada pulido.
- **Comparar modelos:** cada dictado del historial dice qué modelo lo pulió y cuánto tardó, y «Tiempo de pulido · últimos 7 días» muestra por modelo la mediana y cuántos dictados pulió. En el log, la línea `dictation timing` trae `llm=`, `polish=`, `thinking=` y `reasoned=`.

### Traer el vocabulario de Superwhisper

```bash
stt-md import-superwhisper <carpeta de Superwhisper>/settings/settings.json
```

Lee `vocabulary` y `replacements` de ese archivo y agrega a `[dictation]` lo que falte, sin duplicar (compara sin distinguir mayúsculas; si un reemplazo ya existe para la misma palabra, gana el que ya estaba). Conserva los comentarios de `config.toml`, y la app abierta toma el cambio sola.

### Permisos

| Permiso | Para qué | Sin él |
|---|---|---|
| Micrófono | Grabar reuniones y dictar | No se graba ni se dicta |
| Monitoreo de entrada | Oír la tecla de dictado desde cualquier app | El atajo de dictado no funciona; todo lo demás sí |
| Accesibilidad | Enviar ⌘V a la app que está al frente y leer el título de su ventana | El dictado queda en el portapapeles para pegarlo a mano |

La app arranca y graba reuniones igual aunque falte cualquiera. El estado de cada uno está en **Configuración → Permisos de macOS**, con un botón que abre el panel correspondiente de Ajustes del Sistema. macOS suele pedir reabrir la app después de conceder Monitoreo de entrada. Como con la Grabación de pantalla, los permisos van atados a la firma de la app: con una firma ad-hoc hay que volver a concederlos tras cada compilación.

Limitaciones conocidas: mientras un campo de contraseña tiene el foco macOS no entrega teclas a ninguna app, así que el atajo no responde ahí; ⌘V se envía por posición de tecla, que es la V en cualquier teclado QWERTY; y Esc también le llega a la app que está al frente.


## Formato de la nota

<details>
<summary>Ejemplo en modo Obsidian</summary>

```markdown
---
date: 2026-04-26
day: domingo
time: 14:30
title: "Standup de Acme"
duration_min: 32
tags: [meeting, ai-draft, acme]
people: [juan, maria, diego]
project: "[[acme]]"
area: "trabajo/acme"
event: "Standup semanal"
audio: 2026-04-26-143012-mic.wav
type: meeting
source: stt-md
summary_model: gemini-3.8-flash
---

# Standup de Acme

## Resumen

- Juan terminó el flujo base de onboarding
- Falta validar los textos finales con María
- La integración con el tracker queda priorizada para el próximo sprint

## Decisiones

- Migrar el seguimiento de bugs esta semana

## Action items

- [ ] @juan: validar textos finales con María
- [ ] @maria: avisar al cliente del cambio de endpoint *(plazo: 2026-05-05)*

## Personas

- [[juan]]
- [[maria]]
- [[diego]]

## Transcripción

<details>
<summary>Ver transcripción completa</summary>

[00:00] ...
</details>
```

`area:`, `event:`, `video:` y `summary_model:` aparecen solo cuando hay algo que poner. Con video, la nota suma una sección `## Video` con el mp4 incrustado. Si el resumen falla, la nota trae solo la transcripción y las etiquetas `[meeting, ai-draft]`.

La daily recibe:

```markdown
## 🤖 Agent Log

- 14:30 — [[2026-04-26-1430-standup-de-acme|Standup de Acme]] (32m) — `stt-md`
```

</details>

## Diagnóstico

Todo lo que guarda la app está en `~/Library/Application Support/stt-md/`: `config.toml`, `recordings/`, `queue/`, `models/`, `dictation/`, `usage.jsonl` y `stt-md.log`. El log es el primer lugar a mirar (menú → Ajustes → Ver registro).

Para probar el camino completo sin tocar el menú:

```bash
/Applications/stt-md.app/Contents/MacOS/stt-md --selftest 12          # graba 12 s, detiene y procesa
/Applications/stt-md.app/Contents/MacOS/stt-md --selftest 12 --video  # lo mismo, con pantalla
```

Escribe una nota real en tu carpeta de notas (y una línea en la daily en modo Obsidian), y dice si se grabó el audio del sistema; si dice que no, falta el permiso de Grabación de pantalla. Bórralas después junto con sus WAV.

## Herramientas de línea de comandos

`cargo build --release` deja, además de la app, estos binarios en `target/release/`:

```bash
# Solo transcribir un WAV (sin modelo de lenguaje ni vault):
./target/release/transcribe-wav ruta/al/audio.wav [titulo]

# Rehacer el resumen de una nota existente, desde su transcripción. Imprime el
# JSON del resumen; no escribe nada:
./target/release/resummarize ruta/a/la-nota.md ruta/al/vault [modelo]

# Probar el prompt y Ollama contra tu vault:
STT_MD_VAULT="$HOME/ruta/al/vault" ./target/release/test-summary

# El pipeline completo de la app sobre WAV existentes, contra cualquier vault.
# También sirve para reprocesar una grabación vieja: la nota cae en la semana y
# la daily de la fecha del archivo.
./target/release/test-e2e ruta/a/mic.wav [ruta/a/sys.wav] ruta/al/vault

# Una segunda copia junto a la instalada, con su propia config, cola,
# grabaciones y log (desarrollo, pruebas):
STT_MD_HOME=/tmp/stt-md-dev ./target/release/stt-md
```

## Estructura del código

```
src/
├── main.rs               # bucle de eventos: menú, atajos, socket de control, vigilancia de la grabación
├── lib.rs                # re-exporta los módulos
├── app/
│   ├── menu.rs           # el menú de la barra y qué hace cada clic
│   ├── icon.rs           # glifo de la barra (assets/tray.png como imagen plantilla) y el punto al grabar
│   ├── window.rs         # la ventana: estado de la página y clics mapeados a las acciones del menú
│   └── ui/               # index.html (ventana), pill.html (píldora al grabar), dictation.html (cápsula del dictado)
├── pipeline.rs           # de la grabación a la nota; lo comparten la app, --selftest y test-e2e
├── jobs.rs               # cola persistente, worker en segundo plano, recuperación tras caídas, retención
├── control.rs            # `stt-md toggle|start|stop|status|quit|show` por socket Unix
├── history.rs            # notas escritas, para «Notas recientes»
├── library.rs            # lo que la ventana lista completo: todas las notas y grabaciones
├── logging.rs            # log con hora cuando no hay terminal
├── activity.rs           # evita que macOS duerma la app mientras trabaja
├── app_state.rs          # enum AppState { Idle, Recording }
├── config.rs             # config.toml en Application Support y las cadenas de modelos
├── paths.rs              # rutas de la app (STT_MD_HOME las mueve todas)
├── api_key.rs            # API keys en el Llavero, una por proveedor
├── usage.rs              # gasto de Gemini por mes (usage.jsonl)
├── sounds.rs             # sonidos de inicio y fin
├── notifications.rs      # notificaciones de macOS, siempre desde el hilo principal
├── meeting_detector.rs   # «¿Reunión en curso?» (objetos de proceso de CoreAudio)
├── calendar_reminder.rs  # «¿Grabo?» y el evento en curso (EventKit)
├── audio_utils.rs        # carga de WAV, remuestreo con sinc en ventana, detección de silencio
├── dictation/            # dictado en cualquier app
│   ├── hotkey.rs         # la tecla sola: toque, mantener, cancelar (lógica pura)
│   ├── session.rs        # micrófono + Whisper mientras se habla; chunker.rs corta en las pausas
│   ├── controller.rs     # de soltar la tecla a pegar el texto; engine.rs mantiene el modelo cargado
│   ├── meter.rs          # nivel del micrófono en decibeles, para las barras de la cápsula
│   ├── prompt.rs / polish.rs / replacements.rs   # el pulido y los reemplazos
│   ├── clipboard.rs      # portapapeles → ⌘V → portapapeles de vuelta (detrás de un trait)
│   ├── history.rs        # historial en JSONL y audio por unos días
│   ├── import.rs         # `stt-md import-superwhisper`
│   ├── settings.rs       # la tabla [dictation] de config.toml
│   └── macos.rs          # event tap, NSPasteboard, CGEvent, Accesibilidad, permisos
├── recording/
│   ├── mic.rs            # stream de cpal
│   ├── system_audio.rs   # audio del sistema por ScreenCaptureKit (macOS 13+)
│   ├── screen_video.rs   # pantalla → mp4 HEVC con SCRecordingOutput (macOS 15+)
│   ├── video_mux.rs      # mezcla mic + sistema → pista AAC del mp4 (AVFoundation)
│   └── wav_writer.rs     # escritor hound en su propio hilo, encabezado al día cada 5 s
├── transcription/
│   └── whisper.rs        # whisper-rs: ventanas, progreso, filtros de alucinaciones y eco
├── llm/
│   ├── provider.rs       # las tablas [llm] y [dictation.llm], la cadena de respaldo
│   ├── gemini.rs         # resumen y pulido con Gemini
│   ├── openai.rs         # cualquier proveedor compatible con OpenAI
│   ├── ollama.rs         # /api/generate con format=json
│   ├── models.rs         # la lista de modelos de OpenRouter, leída al abrir la ventana
│   ├── prompts.rs        # prompt del resumen estructurado con el vocabulario del vault
│   └── mod.rs            # MeetingSummary + enforce_vocab()
├── vault/
│   ├── scanner.rs        # walkdir → etiquetas y destinos de enlaces (modo Obsidian)
│   ├── meeting_writer.rs # genera el .md (modo Obsidian)
│   ├── daily_appender.rs # agrega el enlace bajo ## 🤖 Agent Log (modo Obsidian)
│   └── simple_writer.rs  # salida en Markdown plano (modo simple)
└── bin/
    ├── transcribe-wav.rs # WAV → .md con la transcripción, sin modelo de lenguaje
    ├── resummarize.rs    # rehace solo el resumen de una nota existente
    ├── test-summary.rs   # prompt + Ollama en seco (STT_MD_VAULT)
    └── test-e2e.rs       # el pipeline de la app sobre WAV existentes, cualquier vault
```

## Notas de diseño

<details>
<summary>Por qué no Tauri ni Electron</summary>

La app es una máquina de estados que mueve un ícono en la barra y un worker. `tao` y `tray-icon`, del equipo de Tauri, dan menús nativos de AppKit directo.

La ventana no cambia eso: son páginas HTML que `wry` muestra en el WKWebView que ya trae macOS, sin motor web propio ni Node. Solo existe mientras está abierta, y cada clic pasa por las mismas acciones que el menú. El bundle pesa unos 8 MB.
</details>

<details>
<summary>Por qué transcribir al detener y no en vivo</summary>

La implementación de referencia, [Meetily](https://github.com/Zackriya-Solutions/meeting-minutes), transcribe en vivo con Silero VAD y llamadas incrementales a Whisper. Sirve si quieres subtítulos en vivo o que la nota esté lista al instante. Para el caso de stt-md (termina la reunión, la nota cae en el vault, se lee después) procesar al detener es más simple, y como corre en segundo plano no bloquea la siguiente grabación. El dictado sí transcribe mientras se habla, porque ahí cada segundo de espera se nota.
</details>

<details>
<summary>Por qué el filtro de vocabulario</summary>

Lo ingenuo es pedirle al modelo que resuma y ponga algunas etiquetas. Los modelos inventan etiquetas cada vez, y en un año terminas con `#integration`, `#integrations`, `#integraciones`, `#integracion` e `#integration-work` para lo mismo. La solución tiene dos partes:

1. **Acotar el prompt**: escanear el vault, sacar cada etiqueta que ya existe en un frontmatter o como `#inline`, y pasarla al prompt como vocabulario cerrado.
2. **Confiar pero verificar**: cuando el modelo responde, filtrar `tags` y `project_wikilink` contra el vault otra vez. El modelo es entrada no confiable; el vault manda.

Es poco código (`MeetingSummary::enforce_vocab` en `src/llm/mod.rs`), y es lo que permite volcar la salida en una base de conocimiento que dura años.
</details>

## Limitaciones conocidas

- **El audio del sistema necesita macOS 13+ y el permiso de Grabación de pantalla** (ScreenCaptureKit). Sin alguno de los dos se graba solo el micrófono y el menú lo dice.
- **El micrófono oye los parlantes.** Sin audífonos, la pista del micrófono trae una copia tenue de la llamada; las repeticiones exactas se descartan como eco, pero Whisper igual inventa una línea de vez en cuando sobre lo que queda.
- **En Windows, Whisper corre en la CPU.** whisper.cpp tiene backend Vulkan, pero enlaza `vulkan-1.dll` de forma directa y la app no abriría en un PC sin drivers que lo traigan; hacerlo opcional es el siguiente paso.
- **Sin Developer ID ni notarización.** La firma de «Apple Development» basta para tu propio Mac; para distribuirla a otros haría falta un Developer ID (US$99 al año) y notarizar.
- **Pensada en español.** El menú, la ventana y el prompt están en español, y la nota usa encabezados en español. Las rutas del vault ya se configuran (`meetings_dir`, `daily_note`); traducir la interfaz y el esquema queda abierto.

## Roadmap

- [x] Audio del sistema (ScreenCaptureKit, macOS 13+; si no hay, solo micrófono)
- [x] Rutas del vault configurables (`meetings_dir`, `daily_note`, `areas_dir`)
- [x] Rehacer el resumen de una nota con otro modelo (`resummarize`)
- [x] Proveedores de modelo intercambiables (`[llm]`)
- [x] Dictado en cualquier app
- [x] Reuniones en Windows (instalador sin firma)
- [ ] Whisper con GPU en Windows (Vulkan)
- [ ] Transcripción en vivo durante la reunión (VAD)
- [ ] Interfaz y esquema de la nota en otros idiomas
- [ ] Distribución firmada con Developer ID, notarizada y en DMG

## Contribuir

Los PR son bienvenidos, sobre todo traducciones y la transcripción en vivo. Si el cambio no es chico, abre un issue primero para conversar la dirección.

## Licencia

[MIT](./LICENSE): haz lo que quieras, sin garantía.

Las fuentes incluidas, Inter Tight y Geist Mono, van bajo la SIL Open Font License 1.1; sus licencias están en [`assets/fonts`](./assets/fonts).

## Agradecimientos

- [whisper.cpp](https://github.com/ggerganov/whisper.cpp): transcripción local
- [Ollama](https://ollama.com): modelos de lenguaje en local
- [Meetily](https://github.com/Zackriya-Solutions/meeting-minutes): el primo pesado del que esto aprendió
- [tao](https://github.com/tauri-apps/tao) y [tray-icon](https://github.com/tauri-apps/tray-icon): barra de menús y ventana nativas
- [wry](https://github.com/tauri-apps/wry): la ventana sobre el WebKit del sistema

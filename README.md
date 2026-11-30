<div align="center">

# `stt-md`

**Record. Transcribe. Summarize. All local. Straight to Obsidian.**

A 3 MB macOS menubar app that turns your meetings into structured Markdown notes — using local Whisper for speech-to-text and a local LLM for summaries — without ever sending audio to the cloud. Works with any Markdown editor; has a deeper integration mode for Obsidian.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.85+-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![macOS](https://img.shields.io/badge/macOS-11+-000000?logo=apple&logoColor=white)](https://www.apple.com/macos/)
[![Apple Silicon](https://img.shields.io/badge/Apple%20Silicon-Metal%20GPU-blue?logo=apple)](https://developer.apple.com/metal/)
[![100% Local](https://img.shields.io/badge/100%25-local-success)](#why)
[![No Telemetry](https://img.shields.io/badge/no-telemetry-success)](#why)

</div>

---

## How it looks

```
┌─ menubar (top-right of macOS) ──────────────────────────────┐
│  ...other icons...   [STT 12:34]   ⏰ 22:47   🔋 87%         │
└───────────────────────────────────────────────────┬─────────┘
                                                    │ click
                                                    ▼
              ┌────────────────────────────────────────────────┐
              │ ● Grabando 12:34 (mic + sistema) · procesando   │
              │   reunión del 10 nov 11:03: transcribiendo 42%  │
              │ Detener — 12:34                          ⌃⌥⌘R  │
              │ ────────────────────────────────────────────── │
              │ Abrir última nota: Seguimiento de desembolsos   │
              │ Notas recientes                              ▸ │
              │ ⚠ Sin procesar (1)                           ▸ │
              │ ────────────────────────────────────────────── │
              │ Resumen                                      ▸ │
              │ Ajustes                                      ▸ │
              │ ────────────────────────────────────────────── │
              │ Salir                                           │
              └────────────────────────────────────────────────┘
```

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
- **Teclado:** ⌘1 a ⌘6 cambian de sección (las cinco de antes conservan su número; Dictado es ⌘6) y ⌘F busca en las notas, o en los dictados si se está en Dictado.

Con `recording_pill = true` en `config.toml`, mientras se graba con la ventana cerrada aparece una píldora flotante, siempre encima, con el reloj, el nivel y un botón para detener; doble clic en ella abre la ventana.

La ventana usa la paleta ZUPAL (Cal, Bruma, Piedra, Liquen, Niebla, Ceniza, Grafito) y son dos páginas HTML (`src/app/ui/index.html` y `pill.html`) dentro del WebKit del sistema. Inter Tight y Geist Mono van dentro de la app (`assets/fonts`, recortadas al alfabeto latino), así que se ve igual en un Mac que no las tiene instaladas.

La ventana y la píldora siguen la apariencia de macOS y cambian en vivo con ella. El tema oscuro es la misma paleta invertida: fondo Grafito, texto Cal, superficies y líneas derivadas de Grafito, y el botón principal en Cal con texto Grafito.

### El ícono

El ícono nuevo es un anillo de una sola línea con una onda que se convierte en líneas de texto y el punto Niebla, sobre una ficha Cal. El original es `assets/icon.svg`; `AppIcon.icns`, `icon.png` e `icon-256.png` salen de él. El glifo de la menubar es `assets/tray.svg` (`tray.png`, 36 px), cargado como imagen plantilla para que macOS lo pinte según el tema.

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

### Configuración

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

Por defecto todo sigue igual que antes: Gemini si hay API key (o `summary_model`), y el modelo local de Ollama de respaldo. Para usar otro proveedor, tanto para pulir los dictados como para resumir las reuniones, se agrega una tabla `[llm]`:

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

## Pipeline

```mermaid
flowchart LR
    A[🎙 Mic<br/>cpal] --> B[💾 WAV<br/>hound]
    B -->|click Stop| C[🧠 Whisper.cpp<br/>Metal GPU]
    C --> D[📚 Vault scan<br/>walkdir]
    D --> E[🤖 Ollama<br/>structured JSON]
    E --> F[✂️ Vocab filter<br/>kill hallucinated tags]
    F --> G[📝 .md → Obsidian vault]
    F --> H[📅 Append to today's daily]
    G --> I[🔔 macOS notification]
    H --> I

    style A fill:#1f2937,color:#fff,stroke:#374151
    style C fill:#7c3aed,color:#fff,stroke:#5b21b6
    style E fill:#059669,color:#fff,stroke:#047857
    style F fill:#dc2626,color:#fff,stroke:#991b1b
    style G fill:#2563eb,color:#fff,stroke:#1d4ed8
```

## Why

There are great meeting-notes apps already — but most either ship to the cloud, weigh hundreds of megabytes of Electron, or refuse to integrate with the way *you* organize knowledge. `stt-md` is opinionated:

| | Cloud transcribers | [stt-tomi / Meetily](https://github.com/Zackriya-Solutions/meeting-minutes) | **`stt-md`** |
|---|:---:|:---:|:---:|
| Audio leaves your machine | ✅ | ❌ | ❌ |
| Bundle size | ~50–100 MB | ~1.6 GB | **~3 MB** |
| Cold start | varies | 1–2 s | **<500 ms** |
| Backend process | cloud | FastAPI + SQLite | **none (flat files)** |
| UI | Electron / web | Tauri + Next.js | **native AppKit tray** |
| Lines of code | unknown | ~10k+ | **~2k** |
| Output | proprietary | SQLite + JSON | **Markdown into your Obsidian vault** |
| Tag intelligence | none | none | **reuses your existing vault vocabulary** |

The "tag intelligence" piece is the interesting one: most LLM summarizers will happily invent new tags every meeting (`#integration`, `#auth-stuff`, `#team-sync`), polluting your vault with one-off labels. `stt-md` scans your vault first, hands the LLM a closed list of tags you actually use, and *also* filters the LLM's response post-hoc against that list. Hallucinated tags are dropped, not adopted.

## Requirements

- **macOS 11+** on Apple Silicon (uses Metal for Whisper acceleration)
- **[Ollama](https://ollama.ai)** running locally:
  ```bash
  brew install ollama
  ollama pull qwen2.5:7b
  ```
- **A Whisper.cpp GGML model**:
  ```bash
  mkdir -p "$HOME/Library/Application Support/stt-md/models"
  curl -L -o "$HOME/Library/Application Support/stt-md/models/ggml-large-v3-turbo.bin" \
    https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin
  ```
- **Rust 1.85+** (only needed to build from source; the crate uses edition 2024)

## Install

### From source

```bash
git clone https://github.com/dreamxist/stt-md
cd stt-md
make build              # cargo build --release + bundle dist/stt-md.app
open dist/stt-md.app    # macOS will ask for mic permission on first launch
```

### Launch at login

```bash
osascript -e 'tell application "System Events" to make login item at end \
  with properties {path:"/full/path/to/stt-md.app", hidden:true}'
```

To remove later:

```bash
osascript -e 'tell application "System Events" to delete login item "stt-md"'
```

## Configuration

On first launch, `~/Library/Application Support/stt-md/config.toml` is created. Two output modes:

### `simple` mode (default for new installs)

Plain Markdown. Just dumps the summary `.md` to a flat folder. **No Obsidian required** — works with any Markdown editor (VS Code, Bear, Logseq, Notion-import, Apple Notes 16+, GitHub gists, …).

```toml
output_mode = "simple"
output_dir = "/Users/<you>/Documents/stt-md-notes"

ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"

# Optional: domain vocabulary to bias Whisper's spelling of names/jargon.
# whisper_initial_prompt = "Reunión de MiEmpresa: ProyectoX, Kubernetes, Ana, Joaquín."
```

In simple mode the LLM picks tags freely (max 4, lowercase kebab-case) and there's no daily-note coupling. Output looks like:

```
~/Documents/stt-md-notes/
├── 2026-04-27-1430-team-standup.md
├── 2026-04-27-1605-1on1-juan.md
└── 2026-04-28-0930-planning.md
```

### `obsidian` mode

Full vault integration: scans your vault for tags + wikilinks, writes the meeting note into your vault, and appends a wikilink to today's daily under `## 🤖 Agent Log`.

```toml
output_mode = "obsidian"
vault_root = "/Users/<you>/path/to/your-vault"

ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"

# Where meeting notes land and which daily gets the link, relative to the
# vault. Placeholders: {year} {month} {week} (ISO, 2 digits) {date}.
# Defaults shown; adapt to your vault layout:
meetings_dir = "2-calendar/{year}/{month}/meetings"
daily_note = "2-calendar/{year}/{month}/{date}.md"

# Optional: folder whose subfolders (up to 2 levels) are your life/work areas.
# The LLM attributes each meeting to one of them (closed list, hallucinations
# dropped) and it lands as `area:` in the frontmatter.
# areas_dir = "areas"

# Optional: if the daily note doesn't exist yet, create it from this template
# (supports {{date:YYYY-MM-DD}} and {{date:dddd}}) instead of a minimal stub.
# daily_template = "_templates/daily.md"
```

The vault is scanned every time you stop a recording. Hallucinated tags / wikilinks (anything not actually present in the vault) are filtered out post-hoc — the vault is the source of truth, the LLM is treated as untrusted input.

### Meeting reminder (both modes)

If you tend to forget to hit record, stt-md can nudge you: when a meeting app starts using the microphone while stt-md is idle, you get a *"¿Reunión en curso?"* notification. Detection uses CoreAudio process objects (macOS 14+, no extra permissions) against a whitelist of meeting apps — Zoom, Teams, Webex, Slack, Discord, FaceTime, WhatsApp and the major browsers (for Meet & co.). Because it's a whitelist, dictation apps like superwhisper never trigger it.

```toml
meeting_reminder = true   # default; set to false to disable
# Override the built-in whitelist (lowercase bundle-ID prefixes):
# meeting_reminder_apps = ["us.zoom.xos", "com.google.chrome"]
```

It notifies once per meeting and never while already recording. A call is told apart from a voice note by playback: an app that holds the mic *and* plays audio for a few seconds is a call and gets the reminder right away; one that only records (a WhatsApp voice message) has to hold the mic for 45 s first. Short mic drops (<30 s — device switches, reconnects) don't count as a new meeting. On macOS < 14 the detector is silently inactive.

With calendar access granted, the event that is on when you hit record goes along with the recording: the summarizer gets its title as a hint and the note carries it as `event:`.

### Shortcut, CLI and automation

```toml
hotkey = "ctrl+alt+cmd+r"   # default; "" disables it. Read at launch.
```

The shortcut starts and stops a recording from any app. The same thing is available from a terminal — or Raycast, Shortcuts, a Stream Deck — through the app's own binary, which talks to the running instance over a Unix socket:

```bash
/Applications/stt-md.app/Contents/MacOS/stt-md toggle   # or: start | stop
/Applications/stt-md.app/Contents/MacOS/stt-md start --video   # this meeting with screen video (--audio: without)
/Applications/stt-md.app/Contents/MacOS/stt-md status   # JSON: recording, queue, stage
/Applications/stt-md.app/Contents/MacOS/stt-md quit     # what was recording stays queued
/Applications/stt-md.app/Contents/MacOS/stt-md show     # abre la ventana, o la trae al frente
```

### Audio + video (macOS 15+)

Menu → **Modo** picks what a recording captures: **Solo audio** (the default, exactly as before) or **Audio + video (pantalla)**. The choice is remembered across launches; `start --video` / `start --audio` override it for one recording.

With video, the main display is recorded to `<ts>.mp4` next to the WAVs: HEVC encoded by the Mac's media engine (ScreenCaptureKit `SCRecordingOutput`, no ffmpeg), capped at 1920 px wide and 5 fps. When the note is made, the mic and system tracks are mixed, encoded to AAC and added to the mp4 without re-encoding the image. The file then moves next to the note — `<meetings_dir>/attachments/` in obsidian mode, embedded with `![[…]]` under `## Video`; `output_dir` in simple mode, linked from the note. A minute of screen is roughly 3–7 MB depending on how much moves. It uses the Screen Recording permission the system audio already needs; no camera access.

### Stopping and housekeeping

```toml
auto_stop_silence_min = 15   # default; 0 disables it
# keep_recordings_days = 30  # default: keep every WAV forever
# recording_pill = true      # default false: floating pill while recording with the window closed
```

A recording with no voice on either track for `auto_stop_silence_min` minutes stops by itself and its note is processed; the duration ends at the last voice. A reminder comes first, at 5 minutes. `keep_recordings_days` deletes old WAVs (an hour of meeting is about 500 MB); recordings still waiting to become a note are never deleted.

Edits to `config.toml` apply to the next meeting without relaunching (menu → Ajustes → Editar configuración…). A file that doesn't parse leaves the previous settings in force and says so.

## Usage

1. Press the shortcut, or click `STT` in the menubar → **"Empezar reunión"** (Spanish UI; PRs welcome for translations).
2. Talk. The icon shows `STT 12:34` in real time.
3. Press the shortcut again, or **"Detener"**. The note is made in the background — the menu shows the stage and the percentage — and you can start recording the next meeting right away:
   - Each track is low-passed and resampled to 16 kHz.
   - Whisper transcribes with Metal acceleration, mic and system audio separately.
   - The vault is scanned for existing tags and wikilink targets.
   - The summarizer is asked for a structured JSON summary, with the existing tag vocabulary inserted into the prompt as a closed list.
   - Hallucinated tags / wikilinks are filtered out post-hoc.
4. A new file lands at `<vault>/2-calendar/YYYY/MM/meetings/YYYY-MM-DD-HHMM-<slug>.md`.
5. A line is appended to today's daily under `## 🤖 Agent Log`.
6. macOS notification: *Reunión guardada*, and the note shows up under **"Abrir última nota"**.

Transcribing an hour-long call takes about 4–5 minutes on an M3 Pro.

### Nothing gets lost

Every recording is a small file in `queue/` from its first second until its note exists. If the app crashes, the Mac loses power, or you quit mid-meeting, the next launch finds it and finishes the job (the WAV header is refreshed every 5 s, so at most the last seconds are missing). A meeting that fails to process stays under **"⚠ Sin procesar"** with a retry, and a failed summary still produces a note with the full transcript.

## Output format

<details>
<summary>Click to expand example</summary>

```markdown
---
date: 2026-04-26
day: domingo
time: 14:30
title: Acme standup
duration_min: 32
tags: [meeting, ai-draft, acme]
people: [juan, maria, diego]
project: "[[acme]]"
audio: 2026-04-26-1430-acme-standup.wav
type: meeting
source: stt-md
---

# Acme standup

## Resumen
- Juan finished the onboarding base flow
- Pending validation of final copy with María
- Linear integration prioritized for next sprint

## Decisiones
- Migrar tracking de bugs a Linear esta semana

## Action items
- [ ] @juan — Validar textos finales con María
- [ ] @maria — Avisar al cliente sobre cambio de endpoint *(deadline: 2026-05-05)*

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

And the day's daily gets:

```markdown
## 🤖 Agent Log

- 14:30 — [[2-calendar/2026/04/meetings/2026-04-26-1430-acme-standup|Acme standup]] (32m) — `stt-md`
```

</details>

## Project layout

```
src/
├── main.rs              # event loop: menu, shortcut, control socket, recording watchdogs
├── app/
│   ├── menu.rs          # the tray menu and what each click means
│   ├── icon.rs          # menubar glyph, loaded from assets/tray.png as a template image
│   ├── window.rs        # the app window: page state, and page clicks mapped to menu actions
│   └── ui/index.html    # the window's page (ZUPAL palette)
├── lib.rs               # module re-exports
├── pipeline.rs          # recording → note; shared by the app, --selftest and test-e2e
├── jobs.rs              # persistent queue, background worker, crash recovery, retention
├── control.rs           # `stt-md toggle|start|stop|status|show` over a Unix socket
├── history.rs           # notes written, for "Notas recientes"
├── logging.rs           # timestamped log file when there is no terminal
├── activity.rs          # keeps macOS from napping the app while it works
├── dictation/           # dictado en cualquier app
│   ├── hotkey.rs        # la tecla sola: toque, mantener, cancelar (lógica pura)
│   ├── session.rs       # micrófono + whisper mientras se habla; chunker.rs corta en las pausas
│   ├── controller.rs    # de soltar la tecla a pegar el texto; engine.rs mantiene el modelo cargado
│   ├── prompt.rs / polish.rs / replacements.rs   # el pase de limpieza y los reemplazos
│   ├── clipboard.rs     # portapapeles → ⌘V → portapapeles de vuelta (detrás de un trait)
│   ├── history.rs       # historial en JSONL y audio por unos días
│   ├── import.rs        # `stt-md import-superwhisper`
│   ├── settings.rs      # la tabla [dictation] de config.toml
│   └── macos.rs         # event tap, NSPasteboard, CGEvent, Accesibilidad, permisos
├── app_state.rs         # enum AppState { Idle, Recording }
├── config.rs            # TOML config in Application Support
├── paths.rs             # filesystem helpers (STT_MD_HOME moves everything)
├── api_key.rs / usage.rs# Gemini key in the Keychain, monthly spend
├── sounds.rs            # afplay wrappers (Tink / Pop)
├── notifications.rs     # notify-rust for macOS notifications
├── meeting_detector.rs  # "¿Reunión en curso?" reminder (CoreAudio process objects)
├── calendar_reminder.rs # "¿Grabo la reunión?" + current event (EventKit)
├── audio_utils.rs       # WAV load, streaming windowed-sinc resampler, dead-air check
├── recording/
│   ├── mic.rs           # cpal stream
│   ├── system_audio.rs  # ScreenCaptureKit system-audio tap (macOS 13+)
│   ├── screen_video.rs  # screen → HEVC mp4 via SCRecordingOutput (macOS 15+)
│   ├── video_mux.rs     # mic + system mix → AAC track in the mp4 (AVFoundation)
│   └── wav_writer.rs    # hound writer on its own thread, flushed every 5 s
├── transcription/
│   └── whisper.rs       # whisper-rs wrapper: windows, progress, hallucination filters
├── llm/
│   ├── gemini.rs        # optional cloud summarizer
│   ├── models.rs        # OpenRouter's model list, read at runtime, and the window's presets
│   ├── openai.rs        # any OpenAI-compatible provider (OpenRouter, OpenAI, xAI, DeepSeek…)
│   ├── provider.rs      # the [llm] table, the fallback chain
│   ├── ollama.rs        # /api/generate with format=json
│   ├── prompts.rs       # structured-summary prompt with vault vocabulary
│   └── mod.rs           # MeetingSummary + enforce_vocab()
├── vault/
│   ├── scanner.rs       # walkdir → tags + wikilink targets (obsidian mode)
│   ├── meeting_writer.rs# generate the .md (obsidian mode)
│   ├── daily_appender.rs# append link to ## 🤖 Agent Log (obsidian mode)
│   └── simple_writer.rs # plain-markdown output (simple mode)
└── bin/
    ├── transcribe-wav.rs # CLI: WAV → bare-transcript .md (no LLM)
    ├── test-summary.rs   # CLI: prompt + Ollama dry run (set STT_MD_VAULT)
    ├── resummarize.rs    # CLI: redo only the summary of an existing note
    └── test-e2e.rs       # CLI: the app's pipeline on existing WAVs, any vault
```

## CLI helpers

```bash
# Just transcribe a WAV (no Ollama, no vault):
./target/release/transcribe-wav path/to/audio.wav title

# Dry-run the prompt + Ollama against your vault:
STT_MD_VAULT="$HOME/path/to/vault" ./target/release/test-summary

# Full pipeline against any vault directory (also how to reprocess an old
# recording: the note lands in the week and daily of the file's timestamp):
./target/release/test-e2e path/to/mic.wav [path/to/sys.wav] path/to/vault

# Run a second copy next to the installed app, with its own config, queue,
# recordings and log (development, experiments):
STT_MD_HOME=/tmp/stt-md-dev ./target/release/stt-md
```

## Design notes

<details>
<summary>Why no Tauri / Electron</summary>

The whole app is a state machine driving a tray icon and a worker thread. `tao` + `tray-icon` from the Tauri team give native AppKit menus directly.

La ventana no cambia eso: es una página HTML que `wry` muestra en el WKWebView que ya trae macOS, sin motor web propio ni Node. Solo existe mientras está abierta, y cada clic pasa por las mismas acciones que el menú.
</details>

<details>
<summary>Why batch-at-stop instead of streaming VAD</summary>

The reference implementation ([stt-tomi](https://github.com/Zackriya-Solutions/meeting-minutes)) does proper streaming with Silero VAD and incremental Whisper calls during recording. That's a great choice if you want live captions or to reduce the post-stop delay to near-zero. For my use case — meeting ends, drop file in vault, look at it later — batch was simpler and the 30–60 s post-processing is fine. The `processor.rs` slot in the source tree is reserved for a future port of stt-tomi's streaming pipeline.
</details>

<details>
<summary>Why Ollama + the vocab filter</summary>

The naive approach is "ask the LLM to summarize and include some tags." LLMs cheerfully invent tags every time, so over a year you end up with `#integration`, `#integrations`, `#integraciones`, `#integracion`, `#integration-work` all describing the same thing. The fix has two parts:

1. **Constrain the prompt**: scan the vault, extract every tag that already exists in any frontmatter or `#inline` form, and inject that list into the prompt as a closed vocabulary.
2. **Trust but verify**: after the LLM responds, filter `tags` and `project_wikilink` against the vault one more time. The LLM is treated as untrusted input; the vault is the source of truth.

This is a small piece of code (`MeetingSummary::enforce_vocab` in `src/llm/mod.rs`) but it's what makes the output safe to dump into a long-lived knowledge base.
</details>

## Known limitations

- **System audio needs macOS 13+ and Screen Recording permission** (ScreenCaptureKit). Without either, the app records mic-only and says so in the tooltip.
- **Batch at stop**, not streaming — but in the background, so it never blocks the next recording.
- **The mic hears the speakers.** Without headphones the mic track carries a faint copy of the call; exact repeats are dropped as echo, but whisper still invents a line now and then over what is left.
- **No code signing.** macOS will ask "Open Anyway" once per build. For wider distribution you'd need an Apple Developer ID ($99/year).
- **Spanish-Obsidian opinionated.** Menu labels and the prompt template are in Spanish; the output schema assumes a `2-calendar/YYYY/MM/` daily-note vault. Both are easy to adapt — PRs welcome.

## Roadmap

- [x] System audio capture (ScreenCaptureKit, macOS 13+; falls back to mic-only)
- [ ] VAD streaming during recording (port stt-tomi's Silero pipeline)
- [ ] Configurable output schema (multilingual labels, alternative folder layouts)
- [ ] Re-process an existing `.md` (re-run the summarizer with a different model)
- [ ] Code signing + DMG distribution

## Contributing

PRs welcome — especially for translations, alternative vault layouts, or the Whisper streaming port. Open an issue first if it's a non-trivial change so we can align on direction.

## License

[MIT](./LICENSE) — do whatever you want, no warranty.

The bundled fonts, Inter Tight and Geist Mono, are under the SIL Open Font License 1.1; their licenses are in [`assets/fonts`](./assets/fonts).

## Acknowledgements

- [whisper.cpp](https://github.com/ggerganov/whisper.cpp) — local STT
- [Ollama](https://ollama.ai) — local LLM runtime
- [stt-tomi / Meetily](https://github.com/Zackriya-Solutions/meeting-minutes) — the heavyweight cousin this learned from
- [tao](https://github.com/tauri-apps/tao) + [tray-icon](https://github.com/tauri-apps/tray-icon) — native menubar and window
- [wry](https://github.com/tauri-apps/wry) — the window's page on the system WebKit

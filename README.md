# Mutavox

Modulador de voz en tiempo real para Linux, escrito en Rust. El procesamiento
en vivo (detección de tono y TD-PSOLA) está hecho desde cero.

## App de escritorio

```bash
cargo build --release
./target/release/mutavox-app
```

Mientras está abierta aparece un micrófono llamado «Mutavox»: elegilo en
Discord o en el juego. La forma azul es tu voz. Arrastrala para cambiarla:

- de izquierda a derecha, de más grave a más aguda;
- de abajo arriba, de garganta grande a garganta chica.

También se mueve con las flechas del teclado. Con **+** guardás la voz.

### Escribir con una voz clonada

En la pestaña **Escribir**, la app dice lo que escribas con la voz de una
grabación. Todo corre en tu computadora. Hace falta preparar dos cosas, una vez:

1. El programa que genera las voces, [Pocket TTS](https://github.com/kyutai-labs/pocket-tts).
   Se compila con `./scripts/instalar-pocket-tts.sh`, que además necesita `cmake`
   y un compilador de C++.
2. El modelo en español (219 MB). La app te guía: hay que aceptar las condiciones
   de Kyutai con una cuenta de Hugging Face.

Después, **Voz nueva** crea una voz con 10 a 30 segundos de una sola persona, sin
música (WAV, MP3, M4A, FLAC u OGG Vorbis). **Decir** manda la frase a donde va tu
voz, **Escuchar** la reproduce solo para vos y **Guardar** hace un WAV, que lleva
una nota de que es una voz generada.

Copiá solo tu voz o la de quien te dio permiso: lo exigen las condiciones del
modelo, y también vale para actores y personajes.

Generar necesita unos 700 MB de memoria libres. En un Celeron N4020 tarda algo
más del doble de lo que dura la frase.

## Terminal

```bash
# Micrófono virtual, con una voz armada
./target/release/mutavox vivo --microfono --voz monstruo

# Escucharse (con auriculares), con valores propios
./target/release/mutavox vivo --tono -5 --formante -3 --eco 30

# Una grabación WAV (la salida es mono de 16 bits)
./target/release/mutavox archivo voz.wav salida.wav --voz ardilla

./target/release/mutavox voces
./target/release/mutavox dispositivos
```

- `--tono`: de -24 a 24 semitonos.
- `--formante`: de -12 a 12 semitonos.
- `--robot` y `--eco`: de 0 a 100.

Las voces guardadas están en `~/.config/mutavox/voces.json`; las clonadas y el
modelo, en `~/.local/share/mutavox`.

## Partes

| Carpeta | Qué es |
|---|---|
| `crates/voz` | el procesamiento, sin audio ni sistema operativo |
| `crates/motor` | micrófono, salidas, archivos, voces guardadas y clonadas |
| `crates/cli` | la terminal |
| `crates/app` | la app de escritorio |

## Requisitos

Linux con PipeWire. Para compilar hacen falta `clang` y los archivos de
desarrollo de PipeWire y ALSA.

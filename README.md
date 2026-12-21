# Mutavox

Modulador de voz en tiempo real, escrito en Rust. El procesamiento de la voz
(detección de tono y TD-PSOLA) está hecho desde cero en `src/voz.rs`.

## Uso

```bash
cargo build --release

# Micrófono en vivo (con auriculares)
./target/release/mutavox vivo --tono -5 --formante -3

# Como micrófono virtual: elegí «Mutavox» en Discord o en el juego
./target/release/mutavox vivo --microfono --tono -5 --formante -3

# Una grabación WAV (la salida es mono de 16 bits)
./target/release/mutavox archivo voz.wav salida.wav --tono 7 --formante 3

# Ver micrófonos y salidas
./target/release/mutavox dispositivos
```

- `--tono`: de -24 a 24 semitonos. Negativo es más grave.
- `--formante`: de -12 a 12 semitonos. Negativo suena a garganta más grande,
  positivo a garganta más chica.

## Requisitos

Linux con PipeWire. Para compilar hacen falta `clang` y los archivos de
desarrollo de PipeWire y ALSA.

//! Procesa una grabación WAV.

use std::path::Path;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use mutavox_voz::{Modulador, Voz};

use crate::Resultado;
use crate::audio::procesar_completo;

/// Escribe `origen` con otra voz en `destino`, que no debe existir. Devuelve los segundos.
pub fn convertir(voz: Voz, origen: &Path, destino: &Path) -> Resultado<f32> {
    if destino.exists() {
        return Err(format!("{} ya existe; elegí otro nombre", destino.display()).into());
    }
    let mut lector =
        WavReader::open(origen).map_err(|e| format!("no pude abrir {}: {e}", origen.display()))?;
    let spec = lector.spec();
    let intercaladas: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => lector.samples::<f32>().collect::<Result<_, _>>()?,
        SampleFormat::Int => {
            let escala = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            lector
                .samples::<i32>()
                .map(|m| m.map(|v| v as f32 * escala))
                .collect::<Result<_, _>>()?
        }
    };
    let canales = spec.channels as usize;
    let mono = intercaladas
        .chunks_exact(canales)
        .map(|c| c.iter().sum::<f32>() / canales as f32)
        .collect();

    let resultado = procesar_completo(&mut Modulador::new(spec.sample_rate, voz), mono);

    let mut escritor = WavWriter::create(
        destino,
        WavSpec {
            channels: 1,
            sample_rate: spec.sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        },
    )?;
    for m in &resultado {
        escritor.write_sample((m * i16::MAX as f32).round() as i16)?;
    }
    escritor.finalize()?;
    Ok(resultado.len() as f32 / spec.sample_rate as f32)
}

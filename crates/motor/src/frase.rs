//! Una frase ya generada: escucharla, mandarla al micrófono o guardarla.

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};

use crate::Resultado;

/// La del modelo de voz.
pub const FRECUENCIA: u32 = 24_000;

const ACLARACION: &str = "Voz generada por computadora con Mutavox";

#[derive(Clone, Debug)]
pub struct Frase {
    /// Mono, a `FRECUENCIA`.
    pub muestras: Vec<f32>,
}

impl Frase {
    pub fn segundos(&self) -> f32 {
        self.muestras.len() as f32 / FRECUENCIA as f32
    }

    /// Guarda un WAV que dice adentro que la voz es generada.
    pub fn guardar(&self, ruta: &Path) -> Resultado<()> {
        let spec = WavSpec {
            channels: 1,
            sample_rate: FRECUENCIA,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut w = WavWriter::create(ruta, spec)
            .map_err(|e| format!("no pude guardar en {}: {e}", ruta.display()))?;
        for m in &self.muestras {
            w.write_sample((m.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)?;
        }
        w.finalize()?;

        let mut texto = ACLARACION.as_bytes().to_vec();
        texto.push(0);
        texto.resize(texto.len().next_multiple_of(2), 0);
        let mut f = OpenOptions::new().read(true).write(true).open(ruta)?;
        f.seek(SeekFrom::End(0))?;
        f.write_all(b"LIST")?;
        f.write_all(&(12 + texto.len() as u32).to_le_bytes())?;
        f.write_all(b"INFOICMT")?;
        f.write_all(&(texto.len() as u32).to_le_bytes())?;
        f.write_all(&texto)?;
        let total = f.stream_position()? as u32;
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&(total - 8).to_le_bytes())?;
        Ok(())
    }
}

/// Una frase sonando. La comparten la interfaz y un hilo de audio, sin bloqueos.
pub struct Toma {
    muestras: Vec<f32>,
    lugar: AtomicUsize,
    parar: AtomicBool,
}

impl Toma {
    pub fn new(frase: &Frase, frecuencia: u32) -> Arc<Self> {
        Arc::new(Self {
            muestras: remuestrear(&frase.muestras, FRECUENCIA, frecuencia),
            lugar: AtomicUsize::new(0),
            parar: AtomicBool::new(false),
        })
    }

    pub fn terminada(&self) -> bool {
        self.lugar.load(Relaxed) >= self.muestras.len()
    }

    pub fn parar(&self) {
        self.parar.store(true, Relaxed);
    }

    /// Suma lo que sigue a `salida`. Al parar baja en ese bloque, sin chasquido.
    pub(crate) fn sumar(&self, salida: &mut [f32]) {
        let desde = self.lugar.load(Relaxed).min(self.muestras.len());
        let largo = salida.len() as f32;
        let parar = self.parar.load(Relaxed);
        for (i, (s, m)) in salida.iter_mut().zip(&self.muestras[desde..]).enumerate() {
            *s += if parar { m * (1.0 - (i + 1) as f32 / largo) } else { *m };
        }
        self.lugar.store(if parar { self.muestras.len() } else { desde + salida.len() }, Relaxed);
    }
}

/// Reproduce una frase en la salida predeterminada, solo para quien la escribió.
pub struct Parlante {
    pub toma: Arc<Toma>,
    _flujo: cpal::Stream,
}

impl Parlante {
    pub fn tocar(frase: &Frase) -> Resultado<Self> {
        let salida =
            cpal::default_host().default_output_device().ok_or("no hay salida de audio")?;
        let config = salida.default_output_config()?.config();
        let canales = config.channels as usize;
        let toma = Toma::new(frase, config.sample_rate);
        let suena = toma.clone();
        let mut mono = Vec::with_capacity(16_384);
        let flujo = salida.build_output_stream(
            config,
            move |datos: &mut [f32], _: &_| {
                mono.clear();
                mono.resize(datos.len() / canales, 0.0);
                suena.sumar(&mut mono);
                for (cuadro, m) in datos.chunks_exact_mut(canales).zip(&mono) {
                    cuadro.fill(*m);
                }
            },
            |_| {},
            None,
        )?;
        flujo.play()?;
        Ok(Self { toma, _flujo: flujo })
    }
}

/// Cambia la frecuencia de muestreo con un filtro sinc.
pub fn remuestrear(x: &[f32], de: u32, a: u32) -> Vec<f32> {
    if de == a || x.is_empty() {
        return x.to_vec();
    }
    let mcd = {
        let (mut p, mut q) = (de, a);
        while q != 0 {
            (p, q) = (q, p % q);
        }
        p
    };
    let (arriba, abajo) = ((a / mcd) as usize, (de / mcd) as usize);
    let corte = (a as f32 / de as f32).min(1.0) * 0.94;
    let mitad = (16.0 / corte).ceil() as isize;
    // Un filtro por cada posición posible entre dos muestras.
    let filtros: Vec<Vec<f32>> = (0..arriba)
        .map(|fase| {
            let f: Vec<f32> = (1 - mitad..=mitad)
                .map(|k| {
                    let t = k as f32 - fase as f32 / arriba as f32;
                    let p = std::f32::consts::PI * t;
                    let sinc = if t.abs() < 1e-6 { corte } else { (p * corte).sin() / p };
                    let v = (p / (2.0 * mitad as f32)).cos().max(0.0);
                    sinc * v * v
                })
                .collect();
            let suma: f32 = f.iter().sum();
            f.into_iter().map(|c| c / suma).collect()
        })
        .collect();
    (0..x.len() * arriba / abajo)
        .map(|n| {
            let lugar = n * abajo;
            let primera = (lugar / arriba) as isize + 1 - mitad;
            filtros[lugar % arriba]
                .iter()
                .enumerate()
                .filter_map(|(i, c)| Some(c * x.get(usize::try_from(primera + i as isize).ok()?)?))
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn tono(hz: f32, f: u32) -> Vec<f32> {
        (0..f).map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / f as f32).sin()).collect()
    }

    #[test]
    fn remuestrea_sin_deformar() {
        for (de, a) in [(24_000, 48_000), (24_000, 44_100), (44_100, 24_000), (48_000, 24_000)] {
            let y = remuestrear(&tono(1000.0, de), de, a);
            assert_eq!(y.len(), a as usize);
            let peor = y.iter().zip(tono(1000.0, a)).skip(200).take(a as usize - 400);
            let peor = peor.map(|(p, q)| (p - q).abs()).fold(0.0, f32::max);
            assert!(peor < 0.003, "{de} -> {a}: {peor}");
        }
        // Lo que no entra en la frecuencia nueva desaparece en vez de sonar mal.
        let y = remuestrear(&tono(15_000.0, 48_000), 48_000, 24_000);
        assert!(y[200..23_000].iter().all(|m| m.abs() < 0.003));
    }

    #[test]
    fn la_toma_suena_una_vez_y_se_puede_parar() {
        let frase = Frase { muestras: vec![0.5; 1000] };
        let t = Toma::new(&frase, FRECUENCIA);
        let mut b = [0.1; 600];
        t.sumar(&mut b);
        assert!(b.iter().all(|m| *m == 0.6) && !t.terminada());
        b = [0.0; 600];
        t.sumar(&mut b);
        assert!(b[399] == 0.5 && b[400] == 0.0 && t.terminada());

        let t = Toma::new(&frase, FRECUENCIA);
        t.parar();
        let mut b = [0.0; 100];
        t.sumar(&mut b);
        assert!(b[0] > 0.49 && b[99] == 0.0 && t.terminada());
    }

    #[test]
    fn el_wav_aclara_que_es_generado() {
        let ruta = std::env::temp_dir().join(format!("mutavox-frase-{}.wav", std::process::id()));
        Frase { muestras: vec![0.25; 2400] }.guardar(&ruta).unwrap();
        let datos = std::fs::read(&ruta).unwrap();
        assert_eq!(u32::from_le_bytes(datos[4..8].try_into().unwrap()) as usize, datos.len() - 8);
        assert!(String::from_utf8_lossy(&datos).contains(ACLARACION));
        assert_eq!(hound::WavReader::open(&ruta).unwrap().samples::<i16>().count(), 2400);
        std::fs::remove_file(&ruta).unwrap();
    }
}

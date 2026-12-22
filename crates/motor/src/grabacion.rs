//! Lee la grabación de una voz y la deja lista para copiar: sin silencios en las
//! puntas, con menos ruido de fondo y a buen volumen.

use std::f32::consts::{PI, TAU};
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::probe::Hint;

use crate::Resultado;
use crate::frase::{FRECUENCIA, remuestrear};

/// Lo que se lee como mucho de un archivo y lo que se usa de ahí, en segundos.
const LECTURA: usize = 180;
const MAXIMO: usize = 30;
const MINIMO: usize = 5;

/// Una grabación de una sola persona, mono y a `FRECUENCIA`.
pub fn preparar(ruta: &Path) -> Resultado<Vec<f32>> {
    let (muestras, frecuencia) = leer(ruta)?;
    let mut x = remuestrear(&muestras, frecuencia, FRECUENCIA);
    quitar_graves(&mut x);
    let mut x = recortar(&limpiar(&x));
    if x.len() < MINIMO * FRECUENCIA as usize {
        return Err(format!("hacen falta al menos {MINIMO} segundos de voz").into());
    }
    let pico = x.iter().fold(0.0f32, |p, m| p.max(m.abs()));
    x.iter_mut().for_each(|m| *m *= 0.8 / pico);
    Ok(x)
}

fn leer(ruta: &Path) -> Resultado<(Vec<f32>, u32)> {
    let archivo = File::open(ruta).map_err(|e| format!("no pude abrir el audio: {e}"))?;
    let mut pista = Hint::new();
    if let Some(ext) = ruta.extension().and_then(|e| e.to_str()) {
        pista.with_extension(ext);
    }
    let no_sirve = "no reconozco ese audio; probá con WAV, MP3, M4A, FLAC u OGG";
    let mut formato = symphonia::default::get_probe()
        .format(
            &pista,
            MediaSourceStream::new(Box::new(archivo), Default::default()),
            &Default::default(),
            &Default::default(),
        )
        .map_err(|_| no_sirve)?
        .format;
    let pista = formato.default_track().ok_or(no_sirve)?;
    let id = pista.id;
    let mut decodificador = symphonia::default::get_codecs()
        .make(&pista.codec_params, &Default::default())
        .map_err(|_| no_sirve)?;

    let (mut mono, mut frecuencia) = (Vec::new(), 0u32);
    while frecuencia == 0 || mono.len() < LECTURA * frecuencia as usize {
        let paquete = match formato.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("el audio está dañado: {e}").into()),
        };
        if paquete.track_id() != id {
            continue;
        }
        match decodificador.decode(&paquete) {
            Ok(audio) => {
                let spec = *audio.spec();
                frecuencia = spec.rate;
                let mut bloque = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
                bloque.copy_interleaved_ref(audio);
                let canales = spec.channels.count().max(1);
                mono.extend(
                    bloque
                        .samples()
                        .chunks_exact(canales)
                        .map(|c| c.iter().sum::<f32>() / canales as f32),
                );
            }
            // Un pedazo roto se saltea.
            Err(Error::DecodeError(_)) => {}
            Err(e) => return Err(format!("el audio está dañado: {e}").into()),
        }
    }
    if mono.is_empty() { Err("ese audio está vacío".into()) } else { Ok((mono, frecuencia)) }
}

/// Saca lo que está por debajo de la voz (golpes, zumbidos): pasaaltos de 70 Hz.
fn quitar_graves(x: &mut [f32]) {
    let w = TAU * 70.0 / FRECUENCIA as f32;
    let alfa = w.sin() / std::f32::consts::SQRT_2;
    let (c, a0) = (w.cos(), 1.0 + alfa);
    let (b0, b1) = ((1.0 + c) / 2.0 / a0, -(1.0 + c) / a0);
    let (a1, a2) = (-2.0 * c / a0, (1.0 - alfa) / a0);
    let (mut z1, mut z2) = (0.0, 0.0);
    for m in x {
        let y = b0 * *m + z1;
        z1 = b1 * *m - a1 * y + z2;
        z2 = b0 * *m - a2 * y;
        *m = y;
    }
}

const VENTANA: usize = 1024;
const SALTO: usize = VENTANA / 4;

/// Baja el ruido constante. El ruido de cada frecuencia es lo que queda en los
/// momentos más callados.
fn limpiar(x: &[f32]) -> Vec<f32> {
    let ventana: Vec<f32> = (0..VENTANA)
        .map(|i| (0.5 - 0.5 * (TAU * i as f32 / VENTANA as f32).cos()).sqrt())
        .collect();
    let mut con_borde = vec![0.0; VENTANA];
    con_borde.extend_from_slice(x);
    con_borde.resize(con_borde.len() + 2 * VENTANA, 0.0);

    let mut cuadros: Vec<Vec<(f32, f32)>> = con_borde
        .windows(VENTANA)
        .step_by(SALTO)
        .map(|c| {
            let mut z: Vec<_> = c.iter().zip(&ventana).map(|(m, v)| (m * v, 0.0)).collect();
            fourier(&mut z, false);
            z
        })
        .collect();

    // Los cuadros de relleno no cuentan para estimar el ruido.
    let utiles = 4..cuadros.len().saturating_sub(8).max(5);
    for f in 0..=VENTANA / 2 {
        let potencia: Vec<f32> =
            cuadros.iter().map(|c| c[f].0 * c[f].0 + c[f].1 * c[f].1).collect();
        let suave: Vec<f32> = (0..potencia.len())
            .map(|i| {
                let v = &potencia[i.saturating_sub(2)..(i + 3).min(potencia.len())];
                v.iter().sum::<f32>() / v.len() as f32
            })
            .collect();
        let mut orden = suave[utiles.start..utiles.end.min(suave.len())].to_vec();
        orden.sort_by(f32::total_cmp);
        // El décimo más callado queda por debajo del promedio del ruido.
        let ruido = 3.0 * orden[orden.len() / 10];
        for (c, p) in cuadros.iter_mut().zip(&suave) {
            let ganancia = (1.0 - ruido / p.max(1e-20)).max(0.0).sqrt().max(0.2);
            c[f] = (c[f].0 * ganancia, c[f].1 * ganancia);
            // La otra mitad es el espejo; en los extremos son la misma frecuencia.
            if f % (VENTANA / 2) != 0 {
                let e = VENTANA - f;
                c[e] = (c[e].0 * ganancia, c[e].1 * ganancia);
            }
        }
    }

    let mut y = vec![0.0; con_borde.len()];
    for (i, mut z) in cuadros.into_iter().enumerate() {
        fourier(&mut z, true);
        for (j, (re, _)) in z.into_iter().enumerate() {
            y[i * SALTO + j] += re * ventana[j] / 2.0;
        }
    }
    y[VENTANA..VENTANA + x.len()].to_vec()
}

/// Transformada rápida de Fourier; el largo tiene que ser potencia de dos.
fn fourier(z: &mut [(f32, f32)], inversa: bool) {
    let n = z.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            z.swap(i, j);
        }
    }
    let mut largo = 2;
    while largo <= n {
        let paso = if inversa { TAU } else { -TAU } / largo as f32;
        let giros: Vec<(f32, f32)> =
            (0..largo / 2).map(|k| ((paso * k as f32).cos(), (paso * k as f32).sin())).collect();
        for grupo in z.chunks_exact_mut(largo) {
            let (a, b) = grupo.split_at_mut(largo / 2);
            for ((a, b), g) in a.iter_mut().zip(b).zip(&giros) {
                let t = (b.0 * g.0 - b.1 * g.1, b.0 * g.1 + b.1 * g.0);
                *b = (a.0 - t.0, a.1 - t.1);
                *a = (a.0 + t.0, a.1 + t.1);
            }
        }
        largo *= 2;
    }
    if inversa {
        z.iter_mut().for_each(|c| *c = (c.0 / n as f32, c.1 / n as f32));
    }
}

/// Saca el silencio de las puntas y se queda con los primeros `MAXIMO` segundos.
fn recortar(x: &[f32]) -> Vec<f32> {
    let cuadro = FRECUENCIA as usize / 50;
    let energia: Vec<f32> =
        x.chunks(cuadro).map(|c| c.iter().map(|m| m * m).sum::<f32>() / c.len() as f32).collect();
    // Promedio de 100 ms, en dB: un golpecito suelto no cuenta como voz.
    let energia: Vec<f32> = (0..energia.len())
        .map(|i| {
            let v = &energia[i.saturating_sub(2)..(i + 3).min(energia.len())];
            10.0 * (v.iter().sum::<f32>() / v.len() as f32).max(1e-9).log10()
        })
        .collect();
    let mut orden = energia.clone();
    orden.sort_by(f32::total_cmp);
    let Some(fuerte) = orden.get(orden.len() * 95 / 100) else { return Vec::new() };
    let ruido = orden[orden.len() / 10];
    // Bastante por debajo de lo más fuerte, pero siempre por encima del ruido.
    let umbral = (fuerte - 25.0).max(ruido + 0.35 * (fuerte - ruido));
    let (Some(a), Some(b)) =
        (energia.iter().position(|e| *e > umbral), energia.iter().rposition(|e| *e > umbral))
    else {
        return Vec::new();
    };
    let margen = 8;
    let desde = a.saturating_sub(margen) * cuadro;
    let hasta = ((b + 1 + margen) * cuadro).min(x.len());
    let mut y = x[desde..hasta.min(desde + MAXIMO * FRECUENCIA as usize)].to_vec();
    let rampa = (cuadro / 2).min(y.len());
    let n = y.len();
    for i in 0..rampa {
        let g = 0.5 - 0.5 * (PI * i as f32 / rampa as f32).cos();
        y[i] *= g;
        y[n - 1 - i] *= g;
    }
    y
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|m| m * m).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Sílabas de 150 Hz con pausas, sobre ruido.
    fn hablado(segundos: usize, ruido: f32) -> Vec<f32> {
        let mut azar = 1u32;
        (0..segundos * FRECUENCIA as usize)
            .map(|i| {
                let t = i as f32 / FRECUENCIA as f32;
                azar = azar.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let r = (azar >> 8) as f32 / (1 << 23) as f32 - 1.0;
                let voz = if t % 0.5 < 0.3 { 0.1 * (TAU * 150.0 * t).sin() } else { 0.0 };
                voz + ruido * r
            })
            .collect()
    }

    /// Para escuchar la limpieza: `MUTAVOX_AUDIO=voz.wav cargo test -- --ignored prepara`.
    #[test]
    #[ignore = "necesita una grabación"]
    fn prepara_una_grabacion() {
        let ruta = std::env::var("MUTAVOX_AUDIO").unwrap();
        let muestras = preparar(Path::new(&ruta)).unwrap();
        let salida = Path::new(&ruta).with_extension("lista.wav");
        crate::frase::Frase { muestras }.guardar(&salida).unwrap();
    }

    #[test]
    fn fourier_ida_y_vuelta() {
        let x: Vec<(f32, f32)> = hablado(1, 0.1)[..VENTANA].iter().map(|m| (*m, 0.0)).collect();
        let mut z = x.clone();
        fourier(&mut z, false);
        fourier(&mut z, true);
        assert!(x.iter().zip(&z).all(|(a, b)| (a.0 - b.0).abs() < 1e-5 && b.1.abs() < 1e-5));
    }

    #[test]
    fn baja_el_ruido_y_respeta_la_voz() {
        let sucio = hablado(6, 0.01);
        let limpio = limpiar(&sucio);
        assert_eq!(limpio.len(), sucio.len());
        let f = FRECUENCIA as usize;
        // Segundo 2: voz de 2,05 a 2,25 y pausa de 2,35 a 2,45.
        let voz = 2 * f + f / 20..2 * f + f / 4;
        let pausa = 2 * f + f * 35 / 100..2 * f + f * 45 / 100;
        let queda = |zona: std::ops::Range<usize>| rms(&limpio[zona.clone()]) / rms(&sucio[zona]);
        assert!((queda(voz.clone()) - 1.0).abs() < 0.1, "voz: {}", queda(voz));
        assert!(queda(pausa.clone()) < 0.5, "pausa: {}", queda(pausa));
    }

    #[test]
    fn recorta_las_puntas() {
        let f = FRECUENCIA as usize;
        let mut x = vec![0.0; 3 * f];
        x.extend(hablado(6, 0.0));
        x.extend(vec![0.0; 2 * f]);
        let largo = recortar(&x).len() as f32 / f as f32;
        assert!((5.8..6.4).contains(&largo), "{largo}");
        // Con ruido en las puntas, que es como graba un micrófono común.
        let mut azar = 1u32;
        for m in &mut x {
            azar = azar.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *m += 0.008 * ((azar >> 8) as f32 / (1 << 23) as f32 - 1.0);
        }
        let largo = recortar(&x).len() as f32 / f as f32;
        assert!((5.8..6.4).contains(&largo), "con ruido: {largo}");
        assert!(recortar(&hablado(40, 0.0)).len() == MAXIMO * f);
        assert!(recortar(&vec![0.0; f]).is_empty());
    }
}

//! Micrófono -> modulador -> salida, en tiempo real.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, Host, StreamConfig};

use crate::voz::Modulador;
use crate::{Ajustes, Resultado};

/// Muestras por bloque que se le piden al servidor de audio (5 ms a 48 kHz).
const BLOQUE: usize = 256;

pub fn listar() -> Resultado<()> {
    let host = cpal::default_host();
    println!("Servidor de audio: {:?}", host.id());
    let predeterminados = [host.default_input_device(), host.default_output_device()];
    for (titulo, es_entrada, pred) in
        [("Entradas", true, &predeterminados[0]), ("Salidas", false, &predeterminados[1])]
    {
        println!("\n{titulo}:");
        if let Some(d) = pred {
            println!("  (predeterminada) {}", d.description()?.name());
        }
        for d in host.devices()? {
            let desc = d.description()?;
            if if es_entrada { desc.supports_input() } else { desc.supports_output() } {
                println!("  {}\n      {}", desc.name(), d.id()?);
            }
        }
    }
    Ok(())
}

fn elegir(host: &Host, id: Option<&str>, entrada: bool) -> Resultado<Device> {
    let cual = if entrada { "entrada" } else { "salida" };
    match id {
        Some(id) => host
            .device_by_id(&id.parse().map_err(|e| format!("id de {cual} inválido «{id}»: {e}"))?)
            .ok_or_else(|| {
                format!("no encuentro la {cual} «{id}»; probá `mutavox dispositivos`").into()
            }),
        None => if entrada { host.default_input_device() } else { host.default_output_device() }
            .ok_or_else(|| format!("no hay ninguna {cual} de audio predeterminada").into()),
    }
}

pub fn en_vivo(ajustes: Ajustes, entrada: Option<&str>, salida: Option<&str>) -> Resultado<()> {
    let host = cpal::default_host();
    let mic = elegir(&host, entrada, true)?;
    let parlante = elegir(&host, salida, false)?;
    let conf_mic = mic.default_input_config()?;
    let conf_sal = parlante.default_output_config()?;
    let frecuencia = conf_sal.sample_rate();
    let config = |canales| StreamConfig {
        channels: canales,
        sample_rate: frecuencia,
        buffer_size: BufferSize::Fixed(BLOQUE as u32),
    };
    let (can_mic, can_sal) = (conf_mic.channels() as usize, conf_sal.channels() as usize);

    let mut modulador = ajustes.modulador(frecuencia);
    let latencia_ms =
        (modulador.latencia() + 3 * BLOQUE) as f32 * 1000.0 / frecuencia as f32;

    // Cola sin bloqueos entre los dos hilos de audio.
    let (mut tx, mut rx) = rtrb::RingBuffer::<f32>::new(frecuencia as usize / 4);
    let cortes = Arc::new(AtomicU32::new(0));
    let cortes_salida = cortes.clone();

    // Al cerrar los flujos cpal avisa «desconectado»; ese aviso no le sirve a nadie.
    let terminando = Arc::new(AtomicBool::new(false));
    let avisar = |nombre: &'static str| {
        let terminando = terminando.clone();
        move |e: cpal::Error| {
            if !terminando.load(Relaxed) {
                eprintln!("{nombre}: {e}");
            }
        }
    };

    let mut mono: Vec<f32> = Vec::with_capacity(16_384);
    let flujo_mic = mic.build_input_stream(
        config(conf_mic.channels()),
        move |datos: &[f32], _: &_| {
            mono.clear();
            mono.extend(datos.chunks_exact(can_mic).map(|c| c.iter().sum::<f32>() / can_mic as f32));
            modulador.procesar(&mut mono);
            for &m in &mono {
                // Si la cola está llena la salida está frenada: ella descarta el atraso.
                let _ = tx.push(m);
            }
        },
        avisar("entrada"),
        None,
    )?;

    let mut sonando = false;
    let flujo_sal = parlante.build_output_stream(
        config(conf_sal.channels()),
        move |datos: &mut [f32], _: &_| {
            let pedidas = datos.len() / can_sal;
            let listas = rx.slots();
            if !sonando {
                sonando = listas >= pedidas + BLOQUE;
            } else if listas < pedidas {
                sonando = false;
                cortes_salida.fetch_add(1, Relaxed);
            }
            if !sonando {
                datos.fill(0.0);
                return;
            }
            // Atraso acumulado (un tirón del sistema): se descarta para no sumar demora.
            if listas > pedidas + 4 * BLOQUE {
                for _ in 0..listas - pedidas - BLOQUE {
                    let _ = rx.pop();
                }
            }
            for cuadro in datos.chunks_exact_mut(can_sal) {
                cuadro.fill(rx.pop().unwrap_or(0.0));
            }
        },
        avisar("salida"),
        None,
    )?;
    flujo_mic.play()?;
    flujo_sal.play()?;

    println!("Entrada: {}", mic.description()?.name());
    println!("Salida:  {}", parlante.description()?.name());
    println!("Demora mínima: {latencia_ms:.0} ms (más la del servidor de audio) a {frecuencia} Hz");
    println!("Usá auriculares: con parlantes se acopla el micrófono.");
    print!("Enter para terminar. ");
    io::stdout().flush()?;
    io::stdin().read_line(&mut String::new())?;

    terminando.store(true, Relaxed);
    drop((flujo_mic, flujo_sal));
    println!("Cortes de audio: {}", cortes.load(Relaxed));
    Ok(())
}

/// Pasa una grabación completa por el modulador y compensa su demora.
pub fn procesar_completo(modulador: &mut Modulador, mut muestras: Vec<f32>) -> Vec<f32> {
    let demora = modulador.latencia();
    muestras.resize(muestras.len() + demora, 0.0);
    modulador.procesar(&mut muestras);
    muestras.drain(..demora);
    muestras
}

//! Micrófono -> modulador -> salida, en tiempo real.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, Host, StreamConfig};

use crate::microfono::{self, Microfono};
use crate::voz::Modulador;
use crate::{Ajustes, Resultado};

/// Muestras por bloque que se le piden al servidor de audio (5 ms a 48 kHz).
pub const BLOQUE: usize = 256;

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

/// Lado de salida de la cola entre el hilo del micrófono y el de reproducción.
pub struct Reproductor {
    cola: rtrb::Consumer<f32>,
    sonando: bool,
    cortes: Arc<AtomicU32>,
}

impl Reproductor {
    /// Se llama una vez por bloque, antes de pedir sus muestras.
    pub fn preparar(&mut self, pedidas: usize) {
        let listas = self.cola.slots();
        if !self.sonando {
            self.sonando = listas >= pedidas + BLOQUE;
        } else if listas < pedidas {
            self.sonando = false;
            self.cortes.fetch_add(1, Relaxed);
        }
        // Atraso acumulado (un tirón del sistema, o nadie estaba escuchando):
        // se descarta para no sumar demora.
        if self.sonando && listas > pedidas + 4 * BLOQUE {
            for _ in 0..listas - pedidas - BLOQUE {
                let _ = self.cola.pop();
            }
        }
    }

    pub fn siguiente(&mut self) -> f32 {
        if self.sonando { self.cola.pop().unwrap_or(0.0) } else { 0.0 }
    }
}

/// A dónde va la voz modulada.
pub enum Destino<'a> {
    Salida(Option<&'a str>),
    MicrofonoVirtual,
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

pub fn en_vivo(ajustes: Ajustes, entrada: Option<&str>, destino: Destino) -> Resultado<()> {
    let host = cpal::default_host();
    let mic = match (&destino, entrada) {
        (Destino::MicrofonoVirtual, None) => {
            elegir(&host, Some(&format!("pipewire:{}", microfono::entrada_real()?)), true)?
        }
        _ => elegir(&host, entrada, true)?,
    };
    let conf_mic = mic.default_input_config()?;
    let parlante = match destino {
        Destino::Salida(id) => {
            let d = elegir(&host, id, false)?;
            let conf = d.default_output_config()?;
            Some((d, conf))
        }
        Destino::MicrofonoVirtual => None,
    };
    let frecuencia = parlante.as_ref().map_or(conf_mic.sample_rate(), |(_, c)| c.sample_rate());
    let config = |canales| StreamConfig {
        channels: canales,
        sample_rate: frecuencia,
        buffer_size: BufferSize::Fixed(BLOQUE as u32),
    };
    let can_mic = conf_mic.channels() as usize;

    let mut modulador = ajustes.modulador(frecuencia);
    let latencia_ms =
        (modulador.latencia() + 3 * BLOQUE) as f32 * 1000.0 / frecuencia as f32;

    // Cola sin bloqueos entre los dos hilos de audio.
    let (mut tx, cola) = rtrb::RingBuffer::<f32>::new(frecuencia as usize / 4);
    let cortes = Arc::new(AtomicU32::new(0));
    let mut reproductor = Reproductor { cola, sonando: false, cortes: cortes.clone() };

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

    println!("Entrada: {}", mic.description()?.name());

    // Se conservan hasta el final: al soltarlos se corta el audio.
    let mut flujo_sal = None;
    let mut virtual_ = None;
    if let Some((d, conf)) = &parlante {
        let can_sal = conf.channels() as usize;
        let flujo = d.build_output_stream(
            config(conf.channels()),
            move |datos: &mut [f32], _: &_| {
                reproductor.preparar(datos.len() / can_sal);
                for cuadro in datos.chunks_exact_mut(can_sal) {
                    cuadro.fill(reproductor.siguiente());
                }
            },
            avisar("salida"),
            None,
        )?;
        flujo.play()?;
        flujo_sal = Some(flujo);
        println!("Salida:  {}", d.description()?.name());
        println!("Usá auriculares: con parlantes se acopla el micrófono.");
    } else {
        virtual_ = Some(Microfono::abrir(frecuencia, reproductor)?);
        println!("Salida:  micrófono virtual «Mutavox»");
        println!("Elegilo como micrófono en Discord o en el juego.");
    }
    flujo_mic.play()?;

    println!("Demora mínima: {latencia_ms:.0} ms (más la del servidor de audio) a {frecuencia} Hz");
    print!("Enter para terminar. ");
    io::stdout().flush()?;
    io::stdin().read_line(&mut String::new())?;

    terminando.store(true, Relaxed);
    drop((flujo_mic, flujo_sal, virtual_));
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

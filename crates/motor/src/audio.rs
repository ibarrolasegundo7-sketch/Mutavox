//! Micrófono -> modulador -> salida, en tiempo real.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, DeviceDirection, Host, StreamConfig};
use mutavox_voz::Modulador;

use crate::microfono::{self, Microfono};
use crate::{Controles, Resultado};

/// Muestras por bloque que se le piden al servidor de audio (5 ms a 48 kHz).
pub const BLOQUE: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct Dispositivo {
    pub id: String,
    pub nombre: String,
}

/// Micrófonos y salidas reales: `(entradas, salidas)`.
pub fn dispositivos() -> Resultado<(Vec<Dispositivo>, Vec<Dispositivo>)> {
    let (mut entradas, mut salidas) = (Vec::new(), Vec::new());
    for d in cpal::default_host().devices()? {
        let desc = d.description()?;
        let nuevo = Dispositivo { id: d.id()?.to_string(), nombre: desc.name().to_owned() };
        // Los alias "default_*" y nuestro propio micrófono no son elecciones útiles.
        if desc.name().starts_with("default_") || nuevo.id.ends_with(microfono::NODO) {
            continue;
        }
        match desc.direction() {
            DeviceDirection::Input => entradas.push(nuevo),
            // PipeWire permite grabar lo que suena en una salida; acá no interesa.
            _ if desc.supports_output() => salidas.push(nuevo),
            _ => {}
        }
    }
    Ok((entradas, salidas))
}

/// Lado de salida de la cola entre el hilo del micrófono y el de reproducción.
pub struct Reproductor {
    cola: rtrb::Consumer<f32>,
    sonando: bool,
    controles: Arc<Controles>,
}

impl Reproductor {
    /// Se llama una vez por bloque, antes de pedir sus muestras.
    pub fn preparar(&mut self, pedidas: usize) {
        let listas = self.cola.slots();
        if !self.sonando {
            self.sonando = listas >= pedidas + BLOQUE;
        } else if listas < pedidas {
            self.sonando = false;
            self.controles.cortes.fetch_add(1, Relaxed);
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
#[derive(Clone, Debug, PartialEq)]
pub enum Destino {
    /// Una salida por su id, o la predeterminada.
    Salida(Option<String>),
    MicrofonoVirtual,
}

fn elegir(host: &Host, id: Option<&str>, entrada: bool) -> Resultado<Device> {
    let cual = if entrada { "entrada" } else { "salida" };
    match id {
        Some(id) => host
            .device_by_id(&id.parse().map_err(|e| format!("id de {cual} inválido «{id}»: {e}"))?)
            .ok_or_else(|| format!("no encuentro la {cual} «{id}»").into()),
        None => if entrada { host.default_input_device() } else { host.default_output_device() }
            .ok_or_else(|| format!("no hay ninguna {cual} de audio predeterminada").into()),
    }
}

/// Audio en marcha. Al soltarla se corta todo y desaparece el micrófono virtual.
pub struct Sesion {
    pub entrada: String,
    pub salida: String,
    /// Demora propia en milisegundos, sin contar la del servidor de audio.
    pub demora_ms: f32,
    pub frecuencia: u32,
    terminando: Arc<AtomicBool>,
    aviso: Arc<Mutex<Option<String>>>,
    _flujos: (cpal::Stream, Option<cpal::Stream>, Option<Microfono>),
}

impl Sesion {
    /// Último problema del audio (por ejemplo, un micrófono desenchufado).
    pub fn tomar_aviso(&self) -> Option<String> {
        self.aviso.lock().ok()?.take()
    }
}

impl Drop for Sesion {
    fn drop(&mut self) {
        self.terminando.store(true, Relaxed);
    }
}

impl Sesion {
    pub fn abrir(
        controles: Arc<Controles>,
        entrada: Option<&str>,
        destino: &Destino,
    ) -> Resultado<Self> {
        let host = cpal::default_host();
        let mic = match (destino, entrada) {
            (Destino::MicrofonoVirtual, None) => {
                elegir(&host, Some(&format!("pipewire:{}", microfono::entrada_real()?)), true)?
            }
            _ => elegir(&host, entrada, true)?,
        };
        let conf_mic = mic.default_input_config()?;
        let parlante = match destino {
            Destino::Salida(id) => {
                let d = elegir(&host, id.as_deref(), false)?;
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

        let mut modulador = Modulador::new(frecuencia, controles.voz());
        let demora_ms = (modulador.latencia() + 3 * BLOQUE) as f32 * 1000.0 / frecuencia as f32;

        // Cola sin bloqueos entre los dos hilos de audio.
        let (mut tx, cola) = rtrb::RingBuffer::<f32>::new(frecuencia as usize / 4);
        let mut reproductor = Reproductor { cola, sonando: false, controles: controles.clone() };

        // Al cerrar los flujos cpal avisa «desconectado»; ese aviso no le sirve a nadie.
        let terminando = Arc::new(AtomicBool::new(false));
        let aviso = Arc::new(Mutex::new(None));
        let avisar = |nombre: &'static str| {
            let aviso = aviso.clone();
            let terminando = terminando.clone();
            move |e: cpal::Error| {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                // Tropiezos de los que el audio se recupera solo.
                if matches!(e.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                    return;
                }
                if !terminando.load(Relaxed)
                    && let Ok(mut a) = aviso.lock()
                {
                    *a = Some(format!("{nombre}: {e}"));
                }
            }
        };

        let mut mono: Vec<f32> = Vec::with_capacity(16_384);
        let mut volumen = 1.0f32;
        let paso_volumen = 1.0 / (0.005 * frecuencia as f32);
        let flujo_mic = mic.build_input_stream(
            config(conf_mic.channels()),
            move |datos: &[f32], _: &_| {
                mono.clear();
                mono.extend(
                    datos.chunks_exact(can_mic).map(|c| c.iter().sum::<f32>() / can_mic as f32),
                );
                let energia = mono.iter().map(|m| m * m).sum::<f32>() / mono.len().max(1) as f32;
                controles.fijar_nivel(energia.sqrt());
                modulador.fijar(controles.voz());
                modulador.procesar(&mut mono);
                let callado = controles.silenciado() || controles.diciendo();
                let objetivo = if callado { 0.0 } else { 1.0 };
                for m in &mut mono {
                    // Rampa corta para que silenciar no haga un chasquido.
                    volumen += (objetivo - volumen).clamp(-paso_volumen, paso_volumen);
                    *m *= volumen;
                }
                controles.sumar_frase(&mut mono);
                for &m in &mono {
                    // Si la cola está llena la salida está frenada: ella descarta el atraso.
                    let _ = tx.push(m);
                }
            },
            avisar("entrada"),
            None,
        )?;

        let (salida, flujo_sal, virtual_) = if let Some((d, conf)) = &parlante {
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
            (d.description()?.name().to_owned(), Some(flujo), None)
        } else {
            let mic = Microfono::abrir(frecuencia, reproductor)?;
            ("micrófono virtual «Mutavox»".to_owned(), None, Some(mic))
        };
        flujo_mic.play()?;

        Ok(Self {
            entrada: mic.description()?.name().to_owned(),
            salida,
            demora_ms,
            frecuencia,
            terminando,
            aviso,
            _flujos: (flujo_mic, flujo_sal, virtual_),
        })
    }
}

/// Pasa una grabación completa por el modulador y compensa su demora.
pub fn procesar_completo(modulador: &mut Modulador, mut muestras: Vec<f32>) -> Vec<f32> {
    let demora = modulador.latencia();
    muestras.resize(muestras.len() + demora, 0.0);
    modulador.procesar(&mut muestras);
    muestras.drain(..demora);
    muestras
}

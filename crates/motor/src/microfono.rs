//! Micrófono virtual: un flujo de PipeWire que las demás aplicaciones ven como
//! una entrada de audio. Existe solo mientras el programa está corriendo.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use pipewire as pw;
use pw::metadata::Metadata;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamBox, StreamFlags, StreamState};
use pw::types::ObjectType;

use crate::Resultado;
use crate::audio::{BLOQUE, Reproductor};

/// Distinto de "mutavox", que es como cpal llama a sus propios flujos.
pub const NODO: &str = "mutavox_mic";

pub struct Microfono {
    cerrar: pw::channel::Sender<()>,
    hilo: Option<JoinHandle<()>>,
}

impl Microfono {
    /// Publica el micrófono y espera a que PipeWire lo acepte.
    pub fn abrir(frecuencia: u32, reproductor: Reproductor) -> Resultado<Self> {
        let (cerrar, al_cerrar) = pw::channel::channel();
        let (aviso, estado) = mpsc::channel();
        let hilo = std::thread::Builder::new().name("microfono".into()).spawn(move || {
            if let Err(e) = publicar(frecuencia, reproductor, al_cerrar, aviso.clone()) {
                let _ = aviso.send(Err(e.to_string()));
            }
        })?;
        let microfono = Self { cerrar, hilo: Some(hilo) };
        match estado.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(microfono),
            Ok(Err(e)) => Err(format!("no pude crear el micrófono virtual: {e}").into()),
            Err(_) => Err("PipeWire no respondió al crear el micrófono virtual".into()),
        }
    }
}

impl Drop for Microfono {
    fn drop(&mut self) {
        let _ = self.cerrar.send(());
        if let Some(hilo) = self.hilo.take() {
            let _ = hilo.join();
        }
    }
}

fn publicar(
    frecuencia: u32,
    reproductor: Reproductor,
    al_cerrar: pw::channel::Receiver<()>,
    aviso: mpsc::Sender<Result<(), String>>,
) -> Resultado<()> {
    pw::init();
    let bucle = pw::main_loop::MainLoopRc::new(None)?;
    let contexto = pw::context::ContextRc::new(&bucle, None)?;
    let nucleo = contexto.connect_rc(None)?;
    let _cierre = al_cerrar.attach(bucle.loop_(), {
        let bucle = bucle.clone();
        move |()| bucle.quit()
    });

    let flujo = StreamBox::new(
        &nucleo,
        "Mutavox",
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            // Esta clase es la que lo convierte en micrófono para las demás aplicaciones.
            *pw::keys::MEDIA_CLASS => "Audio/Source",
            *pw::keys::NODE_NAME => NODO,
            *pw::keys::NODE_DESCRIPTION => "Mutavox",
            *pw::keys::NODE_VIRTUAL => "true",
            *pw::keys::NODE_LATENCY => format!("{BLOQUE}/{frecuencia}"),
            // Mismo grupo que usa cpal: PipeWire los despierta juntos, sin deriva de reloj.
            "node.group" => format!("cpal-{}", std::process::id()),
            // Prioridad mínima: no debe volverse el micrófono predeterminado por sí solo.
            "priority.session" => "1",
        },
    )?;

    let _oyente = flujo
        .add_local_listener_with_user_data(reproductor)
        .state_changed(move |_, _, _, nuevo| match nuevo {
            StreamState::Paused | StreamState::Streaming => {
                let _ = aviso.send(Ok(()));
            }
            StreamState::Error(e) => {
                eprintln!("micrófono virtual: {e}");
                let _ = aviso.send(Err(e));
            }
            _ => {}
        })
        .process(|flujo, reproductor| {
            const ANCHO: usize = size_of::<f32>();
            let Some(mut bufer) = flujo.dequeue_buffer() else { return };
            let pedidas = bufer.requested() as usize;
            let Some(datos) = bufer.datas_mut().first_mut() else { return };
            let mut escritas = 0;
            if let Some(bytes) = datos.data() {
                let lugar = bytes.len() / ANCHO;
                escritas = if pedidas > 0 { pedidas.min(lugar) } else { lugar };
                reproductor.preparar(escritas);
                for muestra in bytes.as_chunks_mut::<ANCHO>().0.iter_mut().take(escritas) {
                    *muestra = reproductor.siguiente().to_le_bytes();
                }
            }
            let trozo = datos.chunk_mut();
            *trozo.offset_mut() = 0;
            *trozo.stride_mut() = ANCHO as i32;
            *trozo.size_mut() = (escritas * ANCHO) as u32;
        })
        .register()?;

    let mut formato = spa::param::audio::AudioInfoRaw::new();
    formato.set_format(spa::param::audio::AudioFormat::F32LE);
    formato.set_rate(frecuencia);
    formato.set_channels(1);
    let mut posicion = [0; spa::param::audio::MAX_CHANNELS];
    posicion[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    formato.set_position(posicion);
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Format,
            id: spa::sys::SPA_PARAM_EnumFormat,
            properties: formato.into(),
        }),
    )?
    .0
    .into_inner();
    let pod = spa::pod::Pod::from_bytes(&bytes).ok_or("formato de audio inválido")?;

    // Sin AUTOCONNECT: son las otras aplicaciones las que se conectan a él.
    flujo.connect(
        spa::utils::Direction::Output,
        None,
        StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut [pod],
    )?;
    bucle.run();
    Ok(())
}

/// Nombre del micrófono predeterminado en este momento.
///
/// Hay que fijarlo antes de publicar el nuestro: si el usuario eligió Mutavox como
/// predeterminado, seguir "el predeterminado" lo haría escucharse a sí mismo.
pub fn entrada_real() -> Resultado<String> {
    // Si recién cerramos nuestro micrófono y era el predeterminado, el sistema
    // tarda un momento en volver al real.
    for _ in 0..10 {
        match predeterminada()? {
            Some(n) if n == NODO => std::thread::sleep(Duration::from_millis(100)),
            Some(n) => return Ok(n),
            None => {
                return Err("no hay ningún micrófono predeterminado; elegí uno".into());
            }
        }
    }
    Err("Mutavox ya está abierto en otra ventana; cerrala primero".into())
}

fn predeterminada() -> Resultado<Option<String>> {
    pw::init();
    let bucle = pw::main_loop::MainLoopRc::new(None)?;
    let contexto = pw::context::ContextRc::new(&bucle, None)?;
    let nucleo = contexto.connect_rc(None)?;
    let registro = nucleo.get_registry_rc()?;

    let nombre = Rc::new(RefCell::new(None::<String>));
    let vivos = Rc::new(RefCell::new(Vec::new()));
    let _oyente = registro
        .add_listener_local()
        .global({
            let (registro, nombre) = (registro.downgrade(), nombre.clone());
            move |objeto| {
                let es_predeterminados = objeto.type_ == ObjectType::Metadata
                    && objeto.props.and_then(|p| p.get("metadata.name")) == Some("default");
                let Some(registro) = registro.upgrade().filter(|_| es_predeterminados) else {
                    return;
                };
                let Ok(datos) = registro.bind::<Metadata, _>(objeto) else { return };
                let nombre = nombre.clone();
                let oyente = datos
                    .add_listener_local()
                    .property(move |_, clave, _, valor| {
                        if clave == Some("default.audio.source") {
                            *nombre.borrow_mut() = valor.and_then(nombre_en_json);
                        }
                        0
                    })
                    .register();
                vivos.borrow_mut().push((oyente, datos));
            }
        })
        .register();

    // Primera vuelta: aparecen los objetos. Segunda: llegan sus propiedades.
    for _ in 0..2 {
        let esperado = Rc::new(Cell::new(None));
        let _fin = nucleo
            .add_listener_local()
            .done({
                let (bucle, esperado) = (bucle.clone(), esperado.clone());
                move |id, turno| {
                    if id == pw::core::PW_ID_CORE && Some(turno) == esperado.get() {
                        bucle.quit();
                    }
                }
            })
            .register();
        esperado.set(Some(nucleo.sync(0)?));
        bucle.run();
    }

    let encontrado = nombre.take();
    Ok(encontrado)
}

/// Extrae el nombre de `{"name":"..."}`. Los nombres de nodo no llevan comillas.
fn nombre_en_json(texto: &str) -> Option<String> {
    let resto = texto.split_once("\"name\"")?.1;
    resto.split('"').nth(1).map(str::to_owned)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Necesita PipeWire y un micrófono: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn encuentra_el_microfono_predeterminado() {
        let nombre = entrada_real().unwrap();
        println!("predeterminado: {nombre}");
        assert!(!nombre.is_empty() && nombre != NODO);
    }

    #[test]
    fn lee_el_nombre_del_predeterminado() {
        for t in [r#"{"name":"alsa_input.usb-X.mono"}"#, r#"{ "name": "alsa_input.usb-X.mono" }"#] {
            assert_eq!(nombre_en_json(t).as_deref(), Some("alsa_input.usb-X.mono"));
        }
        assert_eq!(nombre_en_json("{}"), None);
    }
}

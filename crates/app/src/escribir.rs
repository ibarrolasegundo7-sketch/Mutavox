//! La pantalla «Escribir»: un texto dicho con una voz clonada.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Button, FontId, Frame, Layout, Rect, RichText, ScrollArea, Stroke,
    TextEdit, Ui, UiBuilder, pos2, vec2,
};
use mutavox_motor::clones::{
    ClonNuevo, DESCARGA_DEL_MODELO, Estado, PAGINA_DEL_MODELO, TEXTO_MAX, Taller, Tarea,
};
use mutavox_motor::frase::{Frase, Parlante, Toma};
use mutavox_motor::{Controles, Sesion};

use crate::panel::{MARGEN, Paleta};

/// Qué hacer con la frase cuando esté.
#[derive(Clone, Copy, PartialEq)]
enum Accion {
    Mandar,
    Escuchar,
    Guardar,
}

enum Trabajo {
    Modelo(Tarea<()>),
    Clon(Tarea<ClonNuevo>),
    Frase { tarea: Tarea<Frase>, voz: String, texto: String, luego: Accion },
}

#[derive(Clone, Copy)]
enum Archivo {
    Modelo,
    Audio,
    Guardar,
}

enum Sonando {
    No,
    Parlante(Parlante),
    Microfono(Arc<Toma>),
}

#[derive(Default)]
struct Formulario {
    audio: Option<PathBuf>,
    nombre: String,
    permiso: bool,
}

pub struct Escribir {
    taller: Option<Taller>,
    /// Se revisa cada tanto: el programa se puede instalar con la app abierta.
    estado: Estado,
    elegida: Option<String>,
    texto: String,
    /// La última frase generada, con la voz y el texto que le corresponden.
    frase: Option<(String, String, Frase)>,
    trabajo: Option<Trabajo>,
    sonando: Sonando,
    nueva: Option<Formulario>,
    confirmar_borrado: bool,
    archivo: Option<(Archivo, mpsc::Receiver<Option<PathBuf>>)>,
    aviso: Option<String>,
}

impl Escribir {
    pub fn new() -> Self {
        let (taller, aviso) = match Taller::abrir() {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let mut e = Self {
            elegida: taller.as_ref().and_then(|t| t.clones().first()).map(|c| c.nombre.clone()),
            taller,
            estado: Estado::FaltaPrograma,
            texto: String::new(),
            frase: None,
            trabajo: None,
            sonando: Sonando::No,
            nueva: None,
            confirmar_borrado: false,
            archivo: None,
            aviso,
        };
        e.revisar();
        e
    }

    pub fn revisar(&mut self) {
        if let Some(t) = &self.taller {
            self.estado = t.estado();
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        zona: Rect,
        p: Paleta,
        controles: &Controles,
        sesion: Option<&Sesion>,
    ) {
        let (centro, pie) = zona.split_top_bottom_at_y(zona.bottom() - 92.0);
        let centro = centro.shrink2(vec2(MARGEN, 8.0));
        ui.scope_builder(UiBuilder::new().max_rect(centro), |ui| {
            ui.set_clip_rect(centro.expand(4.0));
            ui.spacing_mut().button_padding = vec2(12.0, 6.0);
            if self.taller.is_none() {
                // El motivo se lee en el pie.
            } else if self.estado == Estado::FaltaPrograma {
                instalar_programa(ui, p);
            } else if self.estado == Estado::FaltaModelo {
                self.instalar_modelo(ui, p);
            } else if self.nueva.is_some() {
                self.voz_nueva(ui, p);
            } else {
                self.redactar(ui, p);
            }
        });
        if let Some(accion) = self.pie(ui, pie, p, sesion.is_some()) {
            self.pedir(accion, controles, sesion);
        }
        let espera = if self.trabajo.is_some() || self.archivo.is_some() || self.suena() {
            100
        } else {
            1000
        };
        ui.ctx().request_repaint_after(Duration::from_millis(espera));
    }

    fn suena(&self) -> bool {
        !matches!(self.sonando, Sonando::No)
    }

    /// Recoge lo que terminó desde el cuadro anterior.
    pub fn actualizar(&mut self, controles: &Controles, sesion: Option<&Sesion>) {
        if match &self.sonando {
            Sonando::No => false,
            Sonando::Parlante(s) => s.toma.terminada(),
            // Sin sesión nadie avanza la frase.
            Sonando::Microfono(t) => t.terminada() || sesion.is_none(),
        } {
            self.sonando = Sonando::No;
        }
        if let Some((cual, fin)) = &self.archivo
            && let Ok(ruta) = fin.try_recv()
        {
            let cual = *cual;
            self.archivo = None;
            if let Some(ruta) = ruta {
                self.con_archivo(cual, ruta);
            }
        }
        let resultado = match &self.trabajo {
            None => None,
            Some(Trabajo::Modelo(t)) => t.terminar().map(|r| r.map(|()| None)),
            Some(Trabajo::Clon(t)) => t.terminar().map(|r| match (r, self.taller.as_mut()) {
                (Ok(nuevo), Some(taller)) => taller
                    .agregar(nuevo)
                    .map(|()| {
                        self.elegida = taller.clones().last().map(|c| c.nombre.clone());
                        self.nueva = None;
                        None
                    })
                    .map_err(|e| e.to_string()),
                (r, _) => r.map(|_| None),
            }),
            Some(Trabajo::Frase { tarea, voz, texto, luego }) => tarea.terminar().map(|r| {
                r.map(|frase| {
                    self.frase = Some((voz.clone(), texto.clone(), frase));
                    Some(*luego)
                })
            }),
        };
        match resultado {
            None => return,
            Some(Err(e)) => self.aviso = Some(e),
            Some(Ok(None)) => {}
            Some(Ok(Some(luego))) => self.usar_frase(luego, controles, sesion),
        }
        self.trabajo = None;
        self.revisar();
    }

    fn con_archivo(&mut self, cual: Archivo, ruta: PathBuf) {
        match cual {
            Archivo::Modelo => {
                self.trabajo =
                    self.taller.as_ref().map(|t| Trabajo::Modelo(t.instalar_modelo(&ruta)));
            }
            Archivo::Audio => {
                if let Some(f) = &mut self.nueva {
                    f.audio = Some(ruta);
                }
            }
            Archivo::Guardar => {
                if let Some((_, _, frase)) = &self.frase {
                    self.aviso = Some(match frase.guardar(&ruta) {
                        Ok(()) => {
                            let nombre = ruta.file_name().unwrap_or(ruta.as_os_str());
                            format!("Guardado: {}", nombre.to_string_lossy())
                        }
                        Err(e) => e.to_string(),
                    });
                }
            }
        }
    }

    /// Hace algo con la frase escrita; si no está generada, la genera primero.
    fn pedir(&mut self, accion: Accion, controles: &Controles, sesion: Option<&Sesion>) {
        self.aviso = None;
        let Some(voz) = self.elegida.clone() else { return };
        if let Some((v, t, _)) = &self.frase
            && *v == voz
            && *t == self.texto
        {
            return self.usar_frase(accion, controles, sesion);
        }
        match self.taller.as_ref().map(|t| t.decir(&voz, &self.texto)) {
            Some(Ok(tarea)) => {
                let texto = self.texto.clone();
                self.trabajo = Some(Trabajo::Frase { tarea, voz, texto, luego: accion });
            }
            Some(Err(e)) => self.aviso = Some(e.to_string()),
            None => {}
        }
    }

    fn usar_frase(&mut self, accion: Accion, controles: &Controles, sesion: Option<&Sesion>) {
        let Some((_, texto, frase)) = &self.frase else { return };
        match accion {
            Accion::Escuchar => match Parlante::tocar(frase) {
                Ok(s) => self.sonando = Sonando::Parlante(s),
                Err(e) => self.aviso = Some(format!("No pude reproducir: {e}")),
            },
            Accion::Mandar => match sesion {
                Some(s) => {
                    let toma = Toma::new(frase, s.frecuencia);
                    controles.decir(toma.clone());
                    self.sonando = Sonando::Microfono(toma);
                }
                None => self.aviso = Some("No hay audio: revisá la entrada y la salida".into()),
            },
            Accion::Guardar => {
                let inicio: String = texto
                    .chars()
                    .take(30)
                    .map(|c| if c.is_alphanumeric() { c } else { ' ' })
                    .collect();
                let inicio = inicio.split_whitespace().collect::<Vec<_>>().join(" ");
                self.elegir_archivo(Archivo::Guardar, format!("{inicio} (voz generada).wav"));
            }
        }
    }

    /// Abre el selector del sistema en otro hilo, para no congelar la ventana.
    fn elegir_archivo(&mut self, cual: Archivo, nombre: String) {
        let (aviso, fin) = mpsc::channel();
        std::thread::spawn(move || {
            #[cfg(feature = "guion")]
            if let Some(ruta) = crate::guion::archivo(matches!(cual, Archivo::Guardar)) {
                let _ = aviso.send(Some(ruta));
                return;
            }
            let d = rfd::FileDialog::new();
            let _ = aviso.send(match cual {
                Archivo::Modelo => d.add_filter("Modelo de voz", &["safetensors"]).pick_file(),
                Archivo::Audio => d
                    .add_filter("Audio", &["wav", "mp3", "m4a", "flac", "ogg", "mp4", "aac"])
                    .pick_file(),
                Archivo::Guardar => d.add_filter("WAV", &["wav"]).set_file_name(nombre).save_file(),
            });
        });
        self.archivo = Some((cual, fin));
    }

    fn instalar_modelo(&mut self, ui: &mut Ui, p: Paleta) {
        let ocupado = self.trabajo.is_some() || self.archivo.is_some();
        ScrollArea::vertical().show(ui, |ui| {
            titulo(ui, "Falta el modelo de voz");
            parrafo(
                ui,
                p,
                "Es de Kyutai y se baja una sola vez (219 MB). Después todo funciona en tu \
                 computadora, sin internet.",
            );
            ui.add_space(12.0);
            for (n, texto, boton, url) in [
                (
                    1,
                    "Entrá con tu cuenta de Hugging Face, leé las condiciones y aceptalas si \
                     estás de acuerdo.",
                    "Abrir la página",
                    PAGINA_DEL_MODELO,
                ),
                (2, "Con las condiciones aceptadas, bajá el modelo.", "Bajar", DESCARGA_DEL_MODELO),
            ] {
                paso(ui, p, n, texto);
                if ui.button(boton).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
                ui.add_space(10.0);
            }
            paso(ui, p, 3, "Elegí el archivo model.safetensors que se bajó.");
            if ui.add_enabled(!ocupado, Button::new("Elegir el archivo")).clicked() {
                self.aviso = None;
                self.elegir_archivo(Archivo::Modelo, String::new());
            }
        });
    }

    fn voz_nueva(&mut self, ui: &mut Ui, p: Paleta) {
        let ocupado = self.trabajo.is_some() || self.archivo.is_some();
        let Some(f) = &mut self.nueva else { return };
        let (mut elegir, mut crear, mut cancelar) = (false, false, false);
        ScrollArea::vertical().show(ui, |ui| {
            titulo(ui, "Voz nueva");
            parrafo(
                ui,
                p,
                "Hacen falta de 10 a 30 segundos de una sola persona, sin música ni otras voces. \
                 Cuanto más limpio el audio, mejor sale.",
            );
            ui.add_space(12.0);
            ui.add_enabled_ui(!ocupado, |ui| {
                ui.horizontal(|ui| {
                    elegir = ui.button("Elegir audio").clicked();
                    let nombre = f.audio.as_ref().and_then(|a| a.file_name());
                    let nombre = nombre.map_or("Ninguno".into(), |n| n.to_string_lossy());
                    ui.add(egui::Label::new(RichText::new(nombre).color(p.gris)).truncate());
                });
                ui.add_space(8.0);
                ui.add(
                    TextEdit::singleline(&mut f.nombre)
                        .font(FontId::proportional(18.0))
                        .char_limit(24)
                        .desired_width(260.0)
                        .hint_text(RichText::new("Nombre de la voz").size(18.0))
                        .margin(vec2(10.0, 6.0)),
                );
                ui.add_space(8.0);
                ui.checkbox(
                    &mut f.permiso,
                    "Es mi voz, o esa persona me dio permiso para copiarla",
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let listo = f.audio.is_some() && !f.nombre.trim().is_empty() && f.permiso;
                    crear = ui.add_enabled(listo, principal("Crear la voz", p)).clicked();
                    cancelar = ui.button("Volver").clicked();
                });
            });
        });
        if elegir {
            self.elegir_archivo(Archivo::Audio, String::new());
        } else if cancelar {
            self.nueva = None;
            self.aviso = None;
        } else if crear && let (Some(t), Some(audio)) = (&self.taller, &f.audio) {
            self.aviso = None;
            match t.clonar(&f.nombre, audio, f.permiso) {
                Ok(tarea) => self.trabajo = Some(Trabajo::Clon(tarea)),
                Err(e) => self.aviso = Some(e.to_string()),
            }
        }
    }

    fn redactar(&mut self, ui: &mut Ui, p: Paleta) {
        let zona = ui.max_rect();
        let (texto, voces) = zona.split_top_bottom_at_y(zona.bottom() - 44.0);
        let libre = self.trabajo.is_none();
        ui.scope_builder(UiBuilder::new().max_rect(texto), |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_enabled(
                    libre,
                    TextEdit::multiline(&mut self.texto)
                        .font(FontId::proportional(24.0))
                        .frame(Frame::NONE)
                        .char_limit(TEXTO_MAX)
                        .desired_width(f32::INFINITY)
                        .desired_rows(4)
                        .hint_text(RichText::new("Escribí lo que querés decir").size(24.0)),
                );
            });
        });
        ui.painter().hline(zona.x_range(), voces.top(), Stroke::new(1.0, p.linea));
        let voces = voces.with_min_y(voces.top() + 6.0);
        ui.scope_builder(
            UiBuilder::new().max_rect(voces).layout(Layout::right_to_left(Align::Center)),
            |ui| {
                ui.add_enabled_ui(libre, |ui| self.voces(ui, p));
            },
        );
    }

    fn voces(&mut self, ui: &mut Ui, p: Paleta) {
        if ui.button("Voz nueva").clicked() {
            self.nueva = Some(Formulario::default());
            self.aviso = None;
        }
        if let Some(nombre) = self.elegida.clone() {
            let texto = if self.confirmar_borrado { "¿Borrar?" } else { "Borrar" };
            if ui.add(Button::new(texto).frame_when_inactive(false)).clicked() {
                if self.confirmar_borrado
                    && let Some(t) = &mut self.taller
                {
                    if let Err(e) = t.borrar(&nombre) {
                        self.aviso = Some(e.to_string());
                    }
                    self.elegida = t.clones().first().map(|c| c.nombre.clone());
                    self.frase = None;
                }
                self.confirmar_borrado = !self.confirmar_borrado;
            }
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ScrollArea::horizontal().show(ui, |ui| {
                let nombres: Vec<String> = self
                    .taller
                    .iter()
                    .flat_map(|t| t.clones().iter().map(|c| c.nombre.clone()))
                    .collect();
                if nombres.is_empty() {
                    ui.label(RichText::new("Todavía no hay ninguna voz").color(p.gris));
                }
                for nombre in nombres {
                    let esta = self.elegida.as_ref() == Some(&nombre);
                    let color = if esta { p.azul } else { p.gris };
                    let boton = Button::new(RichText::new(&nombre).size(15.0).color(color))
                        .frame_when_inactive(false);
                    let r = ui.add(boton);
                    if esta {
                        let y = r.rect.bottom();
                        ui.painter().hline(
                            r.rect.shrink(6.0).x_range(),
                            y,
                            Stroke::new(2.0, color),
                        );
                    }
                    if r.clicked() {
                        self.elegida = Some(nombre);
                        self.confirmar_borrado = false;
                        self.aviso = None;
                    }
                }
            });
        });
    }

    fn pie(&mut self, ui: &mut Ui, zona: Rect, p: Paleta, hay_audio: bool) -> Option<Accion> {
        let zona = zona.shrink2(vec2(MARGEN, 0.0));
        let redactando = self.estado == Estado::Listo && self.nueva.is_none();
        let botones = Rect::from_min_max(pos2(zona.right() - 330.0, zona.top()), zona.max);
        let mut pedido = None;
        ui.scope_builder(
            UiBuilder::new().max_rect(botones).layout(Layout::right_to_left(Align::Center)),
            |ui| {
                ui.spacing_mut().button_padding = vec2(14.0, 9.0);
                if self.trabajo.is_some() {
                    if ui.button("Cancelar").clicked() {
                        self.trabajo = None;
                        self.aviso = None;
                    }
                } else if let Sonando::Parlante(Parlante { toma, .. }) | Sonando::Microfono(toma) =
                    &self.sonando
                {
                    if ui.button("Parar").clicked() {
                        toma.parar();
                    }
                } else if redactando {
                    let hay = self.elegida.is_some()
                        && self.archivo.is_none()
                        && self.texto.chars().any(char::is_alphanumeric);
                    ui.add_enabled_ui(hay, |ui| {
                        ui.add_enabled_ui(hay_audio, |ui| {
                            if ui.add(principal("Decir", p)).clicked() {
                                pedido = Some(Accion::Mandar);
                            }
                        });
                        if ui.button("Escuchar").clicked() {
                            pedido = Some(Accion::Escuchar);
                        }
                        if ui.button("Guardar").clicked() {
                            pedido = Some(Accion::Guardar);
                        }
                    });
                }
            },
        );

        let texto = Rect::from_min_max(zona.min, pos2(botones.left() - 12.0, zona.bottom()));
        let galera = ui.painter().layout(
            self.detalle(hay_audio),
            FontId::proportional(14.0),
            p.gris,
            texto.width(),
        );
        let lugar = Align2::LEFT_CENTER.align_size_within_rect(galera.size(), texto).min;
        ui.painter().with_clip_rect(texto).galley(lugar, galera, p.gris);
        pedido
    }

    fn detalle(&self, hay_audio: bool) -> String {
        match &self.trabajo {
            Some(Trabajo::Modelo(t)) => {
                return format!("Comprobando y copiando el modelo… {} %", t.avance() / 10);
            }
            Some(Trabajo::Clon(_)) => {
                return "Copiando la voz… Puede tardar un minuto o más.".into();
            }
            Some(Trabajo::Frase { tarea, texto, .. }) => {
                // Hablando se dicen unas 14 letras por segundo.
                let total = texto.chars().count() as f32 / 14.0;
                let van = tarea.avance() as f32 / 1000.0;
                return format!("Generando… {van:.0} s de unos {:.0}", total.max(van).max(1.0));
            }
            None => {}
        }
        match &self.sonando {
            Sonando::Parlante(_) => return "Sonando solo para vos".into(),
            Sonando::Microfono(_) => {
                return "Diciéndolo. Mientras tanto, tu micrófono está callado.".into();
            }
            Sonando::No => {}
        }
        if let Some(a) = &self.aviso {
            return mayuscula(a);
        }
        if self.estado != Estado::Listo || self.nueva.is_some() {
            return String::new();
        }
        if !hay_audio {
            return "No hay audio: revisá la entrada y la salida".into();
        }
        "«Decir» lo manda a donde va tu voz".into()
    }
}

fn mayuscula(texto: &str) -> String {
    let mut letras = texto.chars();
    letras.next().map(|l| l.to_uppercase().chain(letras).collect()).unwrap_or_default()
}

fn principal(texto: &str, p: Paleta) -> Button<'_> {
    Button::new(RichText::new(texto).color(p.fondo)).fill(p.azul)
}

fn titulo(ui: &mut Ui, texto: &str) {
    ui.label(RichText::new(texto).size(26.0));
    ui.add_space(4.0);
}

fn parrafo(ui: &mut Ui, p: Paleta, texto: &str) {
    ui.label(RichText::new(texto).size(14.0).color(p.gris));
}

fn paso(ui: &mut Ui, p: Paleta, n: u32, texto: &str) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(n.to_string()).color(p.azul));
        ui.add(egui::Label::new(texto).wrap());
    });
}

fn instalar_programa(ui: &mut Ui, p: Paleta) {
    titulo(ui, "Falta el programa que genera las voces");
    parrafo(
        ui,
        p,
        "Se llama pocket-tts y se instala una sola vez. En la carpeta de Mutavox, corré esto en \
         una terminal; en una computadora modesta puede tardar media hora.",
    );
    ui.add_space(12.0);
    ui.add(
        egui::Label::new(RichText::new("./scripts/instalar-pocket-tts.sh").monospace())
            .selectable(true),
    );
}

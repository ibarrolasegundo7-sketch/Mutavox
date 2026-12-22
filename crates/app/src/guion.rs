//! Solo para pruebas (`--features guion`): maneja la ventana sin manos.
//!
//! `MUTAVOX_GUION` lleva pasos separados por `;`:
//! `clic X Y`, `arrastrar X Y X2 Y2`, `texto ...`, `tecla Enter`, `tema claro|oscuro`,
//! `espera MS`, `foto RUTA.ppm` y `salir`.
//!
//! `MUTAVOX_ABRIR` y `MUTAVOX_GUARDAR` reemplazan al selector de archivos.

use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Event, Key, Modifiers, PointerButton, RawInput, Theme, ViewportCommand, pos2,
};

pub fn archivo(guardar: bool) -> Option<std::path::PathBuf> {
    let cual = if guardar { "MUTAVOX_GUARDAR" } else { "MUTAVOX_ABRIR" };
    std::env::var_os(cual).map(Into::into)
}

pub struct Guion {
    pasos: VecDeque<String>,
    desde: Instant,
}

impl Guion {
    pub fn new() -> Self {
        let texto = std::env::var("MUTAVOX_GUION").unwrap_or_default();
        Self {
            pasos: texto.split(';').map(|p| p.trim().to_owned()).collect(),
            desde: Instant::now() + Duration::from_millis(500),
        }
    }

    pub fn avanzar(&mut self, ctx: &egui::Context, entrada: &mut RawInput) {
        ctx.request_repaint_after(Duration::from_millis(30));
        if Instant::now() < self.desde {
            return;
        }
        let Some(paso) = self.pasos.pop_front() else { return };
        let (orden, resto) = paso.split_once(' ').unwrap_or((&paso, ""));
        let n: Vec<f32> = resto.split(' ').filter_map(|v| v.parse().ok()).collect();
        let boton = |x, y, pressed| Event::PointerButton {
            pos: pos2(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        match orden {
            "clic" => entrada.events.extend([
                Event::PointerMoved(pos2(n[0], n[1])),
                boton(n[0], n[1], true),
                boton(n[0], n[1], false),
            ]),
            // En cuadros distintos, como una mano de verdad.
            "arrastrar" => {
                entrada
                    .events
                    .extend([Event::PointerMoved(pos2(n[0], n[1])), boton(n[0], n[1], true)]);
                self.pasos.push_front(format!("soltar {} {}", n[2], n[3]));
                self.pasos.push_front(format!("mover {} {}", n[2], n[3]));
            }
            "mover" => entrada.events.push(Event::PointerMoved(pos2(n[0], n[1]))),
            "soltar" => entrada.events.push(boton(n[0], n[1], false)),
            "texto" => entrada.events.push(Event::Text(resto.to_owned())),
            "tecla" => {
                let key = Key::from_name(resto).expect("tecla desconocida");
                for pressed in [true, false] {
                    entrada.events.push(Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            "tema" => ctx.set_theme(if resto == "claro" { Theme::Light } else { Theme::Dark }),
            "espera" => self.desde = Instant::now() + Duration::from_millis(n[0] as u64),
            "foto" => {
                let ruta = resto.to_owned();
                ctx.request_screenshot(move |imagen| {
                    let mut f = std::fs::File::create(&ruta).expect("no pude crear la foto");
                    writeln!(f, "P6 {} {} 255", imagen.width(), imagen.height()).unwrap();
                    let rgb: Vec<u8> =
                        imagen.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                    f.write_all(&rgb).unwrap();
                });
            }
            "salir" => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => {}
        }
        if orden != "espera" {
            self.desde = Instant::now() + Duration::from_millis(120);
        }
    }
}

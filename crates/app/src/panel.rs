//! La ventana. En «Hablar», la voz es una forma que se arrastra por un campo.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align2, Button, Color32, ComboBox, CornerRadius, FontId, Key, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextEdit, Theme, Ui, Vec2, Visuals, WidgetInfo,
    accesskit::Role, pos2, vec2,
};
use mutavox_motor::voces::Libreta;
use mutavox_motor::{Controles, Destino, Dispositivo, Sesion, VOCES, Voz, dispositivos};

use crate::escribir::Escribir;
use crate::forma::Forma;

/// Semitonos del centro al borde del campo, en ambos ejes.
const ALCANCE: f32 = 12.0;
/// Parte del campo que ocupa ese recorrido; el resto es margen.
const RECORRIDO: f32 = 0.4;
pub const MARGEN: f32 = 24.0;

#[derive(Default)]
pub struct Inicio {
    pub voz: Option<String>,
    pub entrada: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Paleta {
    pub fondo: Color32,
    tinta: Color32,
    pub gris: Color32,
    pub linea: Color32,
    pub azul: Color32,
    apagado: Color32,
}

impl Paleta {
    fn de(tema: Theme) -> Self {
        let c = Color32::from_rgb;
        match tema {
            Theme::Light => Self {
                fondo: c(0xf1, 0xf3, 0xf6),
                tinta: c(0x16, 0x18, 0x1d),
                gris: c(0x5c, 0x62, 0x6d),
                linea: c(0xd3, 0xd7, 0xde),
                azul: c(0x24, 0x47, 0xe0),
                apagado: c(0xa9, 0xaf, 0xba),
            },
            Theme::Dark => Self {
                fondo: c(0x15, 0x17, 0x1c),
                tinta: c(0xee, 0xf0, 0xf4),
                gris: c(0x9d, 0xa4, 0xb0),
                linea: c(0x33, 0x38, 0x42),
                azul: c(0x7c, 0x96, 0xff),
                apagado: c(0x56, 0x5c, 0x68),
            },
        }
    }

    fn visuales(self, tema: Theme) -> Visuals {
        let mut v = if tema == Theme::Dark { Visuals::dark() } else { Visuals::light() };
        v.panel_fill = self.fondo;
        v.window_fill = self.fondo;
        v.window_stroke = Stroke::new(1.0, self.linea);
        v.override_text_color = Some(self.tinta);
        v.selection.bg_fill = self.azul;
        v.selection.stroke = Stroke::new(2.0, self.azul);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.bg_fill = self.linea;
            w.weak_bg_fill = self.linea.gamma_multiply(0.6);
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.5, self.tinta);
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.hovered.weak_bg_fill = self.linea;
        v
    }
}

fn a_pantalla(campo: Rect, tono: f32, formante: f32) -> Pos2 {
    pos2(
        campo.center().x + tono / ALCANCE * RECORRIDO * campo.width(),
        campo.center().y - formante / ALCANCE * RECORRIDO * campo.height(),
    )
}

/// Inversa de `a_pantalla`, redondeada a medio semitono y sin salirse del campo.
fn a_voz(campo: Rect, p: Pos2) -> (f32, f32) {
    let d = p - campo.center();
    (
        ajustar(d.x / campo.width() / RECORRIDO * ALCANCE),
        ajustar(-d.y / campo.height() / RECORRIDO * ALCANCE),
    )
}

fn ajustar(v: f32) -> f32 {
    ((v * 2.0).round() / 2.0).clamp(-ALCANCE, ALCANCE)
}

fn describir(voz: Voz) -> String {
    let mut partes = Vec::new();
    if voz.tono != 0.0 {
        partes.push(match (voz.tono > 0.0, voz.tono.abs() < 4.0) {
            (true, true) => "un poco más aguda",
            (true, false) => "mucho más aguda",
            (false, true) => "un poco más grave",
            (false, false) => "mucho más grave",
        });
    }
    if voz.formante != 0.0 {
        partes.push(if voz.formante < 0.0 {
            "garganta más grande"
        } else {
            "garganta más chica"
        });
    }
    if voz.robot > 0.0 {
        partes.push("robot");
    }
    if voz.eco > 0.0 {
        partes.push("eco");
    }
    let texto = if partes.is_empty() { "sin cambios".to_owned() } else { partes.join(", ") };
    let mut letras = texto.chars();
    letras.next().map(|l| l.to_uppercase().chain(letras).collect()).unwrap_or_default()
}

pub struct Panel {
    /// En «Escribir» en vez de «Hablar».
    escribiendo: bool,
    escribir: Escribir,
    controles: Arc<Controles>,
    sesion: Option<Sesion>,
    error: Option<String>,
    libreta: Option<Libreta>,
    entrada: Option<String>,
    destino: Destino,
    entradas: Vec<Dispositivo>,
    salidas: Vec<Dispositivo>,
    ajustes: bool,
    /// Nombre que se está escribiendo para guardar la voz.
    nombrando: Option<String>,
    confirmar_borrado: bool,
    /// Lo que se ve, que persigue a los valores reales con suavidad.
    tono: f32,
    formante: f32,
    energia: f32,
    fase: f32,
    #[cfg(feature = "guion")]
    guion: crate::guion::Guion,
}

impl Panel {
    pub fn new(ctx: &egui::Context, inicio: Inicio) -> Self {
        for tema in [Theme::Light, Theme::Dark] {
            ctx.set_visuals_of(tema, Paleta::de(tema).visuales(tema));
        }
        let (libreta, mut error) = match Libreta::abrir() {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let voz = match (&inicio.voz, &libreta) {
            (Some(nombre), Some(l)) => l.buscar(nombre).unwrap_or_else(|| {
                error = Some(format!("no hay ninguna voz «{nombre}»"));
                Voz::default()
            }),
            _ => Voz::default(),
        };
        let mut panel = Self {
            escribiendo: false,
            escribir: Escribir::new(),
            controles: Arc::new(Controles::new(voz)),
            sesion: None,
            error: None,
            libreta,
            entrada: inicio.entrada,
            destino: Destino::MicrofonoVirtual,
            entradas: Vec::new(),
            salidas: Vec::new(),
            ajustes: false,
            nombrando: None,
            confirmar_borrado: false,
            tono: voz.tono,
            formante: voz.formante,
            energia: 0.0,
            fase: 0.0,
            #[cfg(feature = "guion")]
            guion: crate::guion::Guion::new(),
        };
        panel.conectar();
        panel.error = panel.error.or(error);
        panel
    }

    fn conectar(&mut self) {
        // Primero se cierra la anterior: no puede haber dos micrófonos «Mutavox».
        self.sesion = None;
        match Sesion::abrir(self.controles.clone(), self.entrada.as_deref(), &self.destino) {
            Ok(s) => {
                self.sesion = Some(s);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn voces(&self) -> Vec<(String, Voz)> {
        match &self.libreta {
            Some(l) => l.todas().map(|(n, v)| (n.to_owned(), v)).collect(),
            None => VOCES.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
        }
    }

    fn fijar(&mut self, voz: Voz) {
        self.controles.fijar_voz(voz);
        self.confirmar_borrado = false;
    }

    fn mover(&mut self, tono: f32, formante: f32) {
        self.fijar(Voz { tono, formante, ..self.controles.voz() });
    }

    fn encabezado(&mut self, ui: &mut Ui, zona: Rect, p: Paleta, actual: Option<&str>) {
        ui.painter().text(
            zona.left_center() + vec2(MARGEN, 0.0),
            Align2::LEFT_CENTER,
            "Mutavox",
            FontId::proportional(16.0),
            p.tinta,
        );
        for (n, nombre) in [(0.0, "Hablar"), (1.0, "Escribir")] {
            let esta = self.escribiendo == (n == 1.0);
            let caja = Rect::from_center_size(
                zona.center() + vec2((n - 0.5) * 84.0, 0.0),
                vec2(80.0, 32.0),
            );
            let texto = RichText::new(nombre).color(if esta { p.tinta } else { p.gris });
            if ui.put(caja, Button::new(texto).frame_when_inactive(false)).clicked() {
                self.escribiendo = n == 1.0;
                self.escribir.revisar();
            }
            if esta {
                let linea = Stroke::new(2.0, p.azul);
                ui.painter().hline(caja.shrink(12.0).x_range(), caja.bottom(), linea);
            }
        }
        let lugar = |n: f32| {
            Rect::from_center_size(
                zona.right_center() - vec2(MARGEN + 10.0 + 40.0 * n, 0.0),
                Vec2::splat(36.0),
            )
        };

        let r = boton(ui, lugar(0.0), "Entrada y salida de audio", p);
        dibujar_ajustes(ui.painter(), r.rect.center(), p.tinta);
        if r.clicked() {
            self.ajustes = !self.ajustes;
            if self.ajustes {
                match dispositivos() {
                    Ok((e, s)) => (self.entradas, self.salidas) = (e, s),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }

        if self.escribiendo {
            return;
        }
        let propia = actual.filter(|n| VOCES.iter().all(|(a, _)| a != n));
        if let Some(nombre) = propia {
            let texto = if self.confirmar_borrado { "¿Borrar?" } else { "Borrar" };
            let zona =
                Rect::from_center_size(lugar(1.0).center() - vec2(20.0, 0.0), vec2(72.0, 32.0));
            if ui.put(zona, Button::new(texto).frame_when_inactive(false)).clicked() {
                if self.confirmar_borrado {
                    if let Some(Err(e)) = self.libreta.as_mut().map(|l| l.borrar(nombre)) {
                        self.error = Some(e.to_string());
                    }
                    self.confirmar_borrado = false;
                } else {
                    self.confirmar_borrado = true;
                }
            }
        } else if actual.is_none() && self.libreta.is_some() && self.nombrando.is_none() {
            let r = boton(ui, lugar(1.0), "Guardar esta voz", p);
            let (c, linea) = (r.rect.center(), Stroke::new(1.5, p.tinta));
            ui.painter().line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], linea);
            ui.painter().line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], linea);
            if r.clicked() {
                self.nombrando = Some(String::new());
            }
        }
    }

    fn campo(&mut self, ui: &mut Ui, campo: Rect, p: Paleta, voces: &[(String, Voz)]) {
        let r = ui.interact(campo, ui.scope_id().with("campo"), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::Pane, true, "Voz: flechas para moverla"));
        if (r.dragged() || r.clicked())
            && let Some(donde) = r.interact_pointer_pos()
        {
            let (tono, formante) = a_voz(campo, donde);
            self.mover(tono, formante);
        }
        // Las flechas mueven la voz salvo que las esté usando otro control.
        if ui.memory(|m| m.focused()).is_none_or(|id| id == r.id) {
            let paso = ui.input(|i| {
                let t = |k| i.key_pressed(k) as i32 as f32 * 0.5;
                vec2(t(Key::ArrowRight) - t(Key::ArrowLeft), t(Key::ArrowUp) - t(Key::ArrowDown))
            });
            if paso != Vec2::ZERO {
                let v = self.controles.voz();
                self.mover(ajustar(v.tono + paso.x), ajustar(v.formante + paso.y));
            }
        }

        let voz = self.controles.voz();
        for (i, (nombre, v)) in voces.iter().enumerate() {
            if v.tono == voz.tono && v.formante == voz.formante {
                continue;
            }
            // Las voces hechas por terminal pueden caer fuera del campo.
            let c = a_pantalla(campo, v.tono, v.formante).clamp(campo.min, campo.max);
            let texto = RichText::new(nombre).size(14.0).color(p.gris);
            let ancho = ui
                .painter()
                .layout_no_wrap(nombre.clone(), FontId::proportional(14.0), p.gris)
                .size()
                .x;
            let caja = Rect::from_center_size(c, vec2(ancho + 20.0, 32.0));
            ui.push_id(i, |ui| {
                if ui.put(caja, Button::new(texto).frame_when_inactive(false)).clicked() {
                    self.fijar(*v);
                }
            });
        }

        let silencio = self.controles.silenciado() || self.sesion.is_none();
        Forma {
            centro: a_pantalla(campo, self.tono, self.formante).clamp(campo.min, campo.max),
            radio: 44.0 - self.formante * 1.7,
            ondas: 3.0 + (self.tono + ALCANCE).clamp(0.0, 2.0 * ALCANCE) / (2.0 * ALCANCE) * 13.0,
            amplitud: 0.02 + 0.13 * self.energia,
            fase: self.fase,
            robot: voz.robot,
        }
        .pintar(ui.painter(), if silencio { p.apagado } else { p.azul }, voz.eco);
    }

    fn pie(&mut self, ui: &mut Ui, zona: Rect, p: Paleta, actual: Option<&str>) {
        let voz = self.controles.voz();
        let derecha = zona.right() - MARGEN;
        let y = zona.center().y + 6.0;

        let r =
            boton(ui, Rect::from_center_size(pos2(derecha - 24.0, y), Vec2::splat(48.0)), "", p);
        let silencio = self.controles.silenciado();
        r.widget_info(|| {
            WidgetInfo::labeled(
                Role::Button,
                true,
                if silencio { "Activar micrófono" } else { "Silenciar" },
            )
        });
        let (fondo, trazo) = if silencio { (p.fondo, p.tinta) } else { (p.tinta, p.fondo) };
        ui.painter().circle(r.rect.center(), 24.0, fondo, Stroke::new(1.5, p.tinta));
        dibujar_microfono(ui.painter(), r.rect.center(), trazo, silencio);
        if r.has_focus() {
            ui.painter().circle_stroke(r.rect.center(), 28.0, Stroke::new(2.0, p.azul));
        }
        if r.clicked() {
            self.controles.silenciar(!silencio);
        }

        let mut nueva = voz;
        for (n, nombre, valor) in [(1.0, "Eco", &mut nueva.eco), (2.0, "Robot", &mut nueva.robot)] {
            let caja =
                Rect::from_min_size(pos2(derecha - 56.0 - n * 124.0, y - 24.0), vec2(104.0, 48.0));
            ui.painter().text(
                caja.left_top(),
                Align2::LEFT_TOP,
                nombre,
                FontId::proportional(13.0),
                p.gris,
            );
            let barra = Rect::from_min_max(caja.left_top() + vec2(0.0, 22.0), caja.max);
            deslizador(ui, barra, nombre, valor, p);
        }
        if nueva != voz {
            self.fijar(nueva);
        }

        let texto = Rect::from_min_max(
            pos2(zona.left() + MARGEN, zona.top()),
            pos2(derecha - 56.0 - 2.0 * 124.0 - 16.0, zona.bottom()),
        );
        let pintor = ui.painter().with_clip_rect(texto);
        let arriba = pos2(texto.left(), y - 4.0);
        if let Some(mut nombre) = self.nombrando.take() {
            let caja = Rect::from_min_max(pos2(texto.left(), y - 38.0), pos2(texto.right(), y));
            let r = ui.put(
                caja,
                TextEdit::singleline(&mut nombre)
                    .font(FontId::proportional(22.0))
                    .char_limit(24)
                    .align(Align2::LEFT_CENTER)
                    .hint_text("Nombre de la voz"),
            );
            let (entro, salio) =
                ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if entro && !nombre.trim().is_empty() {
                match self.libreta.as_mut().map(|l| l.guardar(&nombre, voz)) {
                    Some(Err(e)) => {
                        self.error = Some(e.to_string());
                        self.nombrando = Some(nombre);
                    }
                    _ => self.error = None,
                }
            } else if !salio {
                r.request_focus();
                self.nombrando = Some(nombre);
            }
        } else {
            let nombre = actual.unwrap_or("Voz nueva");
            // Los nombres largos se achican en vez de cortarse.
            let ancho =
                pintor.layout_no_wrap(nombre.into(), FontId::proportional(36.0), p.tinta).size().x;
            let letra = 36.0 * (texto.width() / ancho).min(1.0);
            pintor.text(arriba, Align2::LEFT_BOTTOM, nombre, FontId::proportional(letra), p.tinta);
        }

        let detalle = if let Some(e) = &self.error {
            e.clone()
        } else if self.nombrando.is_some() {
            "Enter para guardar, Escape para cancelar".into()
        } else if silencio {
            "Silenciado. Nadie te escucha.".into()
        } else {
            describir(voz)
        };
        let galera = pintor.layout(detalle, FontId::proportional(14.0), p.gris, texto.width());
        pintor.galley(pos2(texto.left(), y + 4.0), galera, p.gris);
    }

    fn fila_de_ajustes(&mut self, ui: &mut Ui, zona: Rect, p: Paleta) {
        ui.painter().hline(zona.x_range(), zona.top(), Stroke::new(1.0, p.linea));
        let antes = (self.entrada.clone(), self.destino.clone());
        let mut reintentar = false;
        let interior = zona.shrink2(vec2(MARGEN, 10.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(interior), |ui| {
            ui.horizontal_centered(|ui| {
                let nombre = |lista: &[Dispositivo], id: &str| {
                    lista.iter().find(|d| d.id == id).map_or(id.to_owned(), |d| d.nombre.clone())
                };
                ui.label(RichText::new("Entrada").color(p.gris));
                let elegida = self
                    .entrada
                    .as_deref()
                    .map_or("Predeterminada".into(), |id| nombre(&self.entradas, id));
                ComboBox::from_id_salt("entrada")
                    .width(150.0)
                    .truncate()
                    .selected_text(elegida)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.entrada, None, "Predeterminada");
                        for d in &self.entradas {
                            ui.selectable_value(&mut self.entrada, Some(d.id.clone()), &d.nombre);
                        }
                    });
                ui.add_space(12.0);
                ui.label(RichText::new("Salida").color(p.gris));
                let elegida = match &self.destino {
                    Destino::MicrofonoVirtual => "Micrófono Mutavox".into(),
                    Destino::Salida(Some(id)) => nombre(&self.salidas, id),
                    Destino::Salida(None) => "Predeterminada".into(),
                };
                ComboBox::from_id_salt("salida")
                    .width(150.0)
                    .truncate()
                    .selected_text(elegida)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.destino,
                            Destino::MicrofonoVirtual,
                            "Micrófono Mutavox",
                        );
                        for d in &self.salidas {
                            let destino = Destino::Salida(Some(d.id.clone()));
                            ui.selectable_value(
                                &mut self.destino,
                                destino,
                                format!("{} (con auriculares)", d.nombre),
                            );
                        }
                    });
                ui.add_space(12.0);
                match &self.sesion {
                    Some(s) => {
                        ui.label(
                            RichText::new(format!("Demora {:.0} ms", s.demora_ms)).color(p.gris),
                        );
                    }
                    None => reintentar = ui.button("Reintentar").clicked(),
                }
            });
        });
        if reintentar || antes != (self.entrada.clone(), self.destino.clone()) {
            self.conectar();
        }
    }

    /// Avanza la animación y pide el próximo cuadro solo cuando hace falta.
    fn animar(&mut self, ui: &Ui) {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let voz = self.controles.voz();
        let oye = self.sesion.is_some() && !self.controles.silenciado();
        let meta = if oye { (self.controles.nivel() / 0.15).sqrt().min(1.0) } else { 0.0 };
        // Por debajo de esto es ruido de fondo, no voz.
        let meta = if meta < 0.15 { 0.0 } else { meta };
        let rapidez = if meta > self.energia { 30.0 } else { 8.0 };
        self.energia += (meta - self.energia) * (1.0 - (-rapidez * dt).exp());
        let k = 1.0 - (-14.0 * dt).exp();
        self.tono += (voz.tono - self.tono) * k;
        self.formante += (voz.formante - self.formante) * k;
        self.fase = (self.fase + dt * 5.0 * self.energia) % std::f32::consts::TAU;

        let moviendose = (voz.tono - self.tono).abs() + (voz.formante - self.formante).abs() > 0.02;
        let espera = if moviendose || self.energia > 0.02 {
            33
        } else if oye {
            100
        } else {
            500
        };
        ui.ctx().request_repaint_after(Duration::from_millis(espera));
    }
}

impl eframe::App for Panel {
    #[cfg(feature = "guion")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, entrada: &mut egui::RawInput) {
        self.guion.avanzar(ctx, entrada);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if let Some(aviso) = self.sesion.as_ref().and_then(|s| s.tomar_aviso()) {
            self.sesion = None;
            self.ajustes = true;
            self.error = Some(format!("Se cortó el audio ({aviso})"));
        }
        // También en «Hablar»: una frase pedida sale aunque se cambie de pantalla.
        self.escribir.actualizar(&self.controles, self.sesion.as_ref());
        let p = Paleta::de(if ui.visuals().dark_mode { Theme::Dark } else { Theme::Light });
        let todo = ui.max_rect();
        ui.painter().rect_filled(todo, 0.0, p.fondo);

        let voz = self.controles.voz();
        let voces = self.voces();
        let actual = voces.iter().find(|(_, v)| *v == voz).map(|(n, _)| n.as_str());

        let alto_ajustes = if self.ajustes { 56.0 } else { 0.0 };
        let (cabeza, resto) = todo.split_top_bottom_at_y(todo.top() + 52.0);
        let (resto, ajustes) = resto.split_top_bottom_at_y(todo.bottom() - alto_ajustes);
        let (campo, pie) = resto.split_top_bottom_at_y(resto.bottom() - 124.0);

        if self.escribiendo {
            self.escribir.ui(ui, resto, p, &self.controles, self.sesion.as_ref());
        } else {
            self.campo(ui, campo, p, &voces);
            self.pie(ui, pie, p, actual);
        }
        self.encabezado(ui, cabeza, p, actual);
        if self.ajustes {
            self.fila_de_ajustes(ui, ajustes, p);
        }
        if !self.escribiendo {
            self.animar(ui);
        }
    }
}

/// Botón sin texto visible; el dibujo lo pone quien lo llama.
fn boton(ui: &mut Ui, zona: Rect, nombre: &str, p: Paleta) -> Response {
    let r = ui.interact(zona, ui.scope_id().with(("boton", nombre)), Sense::click());
    if !nombre.is_empty() {
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, nombre));
        if r.hovered() || r.has_focus() {
            ui.painter().rect_filled(zona, 8.0, p.linea);
        }
        return r.on_hover_text(nombre);
    }
    r
}

/// Barra fina de 0 a 1. Se arrastra, se toca o se mueve con las flechas.
fn deslizador(ui: &mut Ui, zona: Rect, nombre: &str, valor: &mut f32, p: Paleta) {
    let r = ui.interact(zona, ui.scope_id().with(("deslizador", nombre)), Sense::click_and_drag());
    let (x0, x1, y) = (zona.left() + 7.0, zona.right() - 7.0, zona.center().y);
    if (r.is_pointer_button_down_on() || r.clicked())
        && let Some(donde) = r.interact_pointer_pos()
    {
        *valor = ((donde.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
    }
    if r.has_focus() {
        // Sin esto, egui usa las flechas para saltar a otro control.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                egui::EventFilter { horizontal_arrows: true, ..Default::default() },
            );
        });
        let pasos = ui.input(|i| {
            i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32
        });
        *valor = (*valor + pasos * 0.05).clamp(0.0, 1.0);
    }
    r.widget_info(|| WidgetInfo::slider(true, (*valor * 100.0).round() as f64, nombre));

    let x = x0 + *valor * (x1 - x0);
    ui.painter().hline(x0..=x1, y, Stroke::new(2.0, p.linea));
    ui.painter().hline(x0..=x, y, Stroke::new(2.0, p.azul));
    let color = if *valor > 0.0 { p.azul } else { p.gris };
    let radio = if r.hovered() || r.dragged() || r.has_focus() { 8.0 } else { 6.5 };
    ui.painter().circle(pos2(x, y), radio, color, Stroke::new(2.0, p.fondo));
}

fn dibujar_ajustes(pintor: &Painter, c: Pos2, color: Color32) {
    for (dy, dx) in [(-4.5, 3.0), (4.5, -3.0)] {
        let y = c.y + dy;
        pintor.hline(c.x - 8.0..=c.x + 8.0, y, Stroke::new(1.5, color));
        pintor.circle_filled(pos2(c.x + dx, y), 3.2, color);
    }
}

fn dibujar_microfono(pintor: &Painter, c: Pos2, color: Color32, tachado: bool) {
    let linea = Stroke::new(1.6, color);
    pintor.rect_filled(Rect::from_center_size(c - vec2(0.0, 3.0), vec2(7.0, 13.0)), 3.5, color);
    let arco = (0..=12)
        .map(|i| {
            let a = i as f32 / 12.0 * std::f32::consts::PI;
            c + vec2(6.5 * a.cos(), -1.0 + 6.5 * a.sin())
        })
        .collect();
    pintor.line(arco, linea);
    pintor.line_segment([c + vec2(0.0, 5.5), c + vec2(0.0, 9.0)], linea);
    if tachado {
        pintor.line_segment([c - vec2(9.0, 9.0), c + vec2(9.0, 9.0)], Stroke::new(2.0, color));
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_campo_y_la_voz_se_corresponden() {
        let campo = Rect::from_min_size(pos2(10.0, 50.0), vec2(700.0, 330.0));
        for (_, v) in VOCES {
            assert_eq!(a_voz(campo, a_pantalla(campo, v.tono, v.formante)), (v.tono, v.formante));
        }
        assert_eq!(a_voz(campo, campo.right_top()), (12.0, 12.0));
    }

    #[test]
    fn la_descripcion_se_lee_bien() {
        assert_eq!(describir(Voz::default()), "Sin cambios");
        assert_eq!(describir(Voz::new(-8.0, -6.0)), "Mucho más grave, garganta más grande");
        assert_eq!(describir(Voz { eco: 0.5, ..Voz::new(2.0, 0.0) }), "Un poco más aguda, eco");
    }
}

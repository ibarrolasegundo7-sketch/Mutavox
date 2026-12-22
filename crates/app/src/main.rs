mod escribir;
mod forma;
#[cfg(feature = "guion")]
mod guion;
mod panel;

use std::process::ExitCode;

use eframe::egui;

fn main() -> ExitCode {
    let mut inicio = panel::Inicio::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--voz", Some(v)) => inicio.voz = Some(v),
            ("--entrada", Some(v)) => inicio.entrada = Some(v),
            _ => {
                eprintln!("Uso: mutavox-app [--voz NOMBRE] [--entrada ID]");
                return ExitCode::FAILURE;
            }
        }
    }
    let opciones = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Mutavox")
            .with_app_id("mutavox")
            .with_inner_size([680.0, 540.0])
            .with_min_inner_size([520.0, 440.0]),
        ..Default::default()
    };
    match eframe::run_native(
        "mutavox",
        opciones,
        Box::new(|cc| Ok(Box::new(panel::Panel::new(&cc.egui_ctx, inicio)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: no pude abrir la ventana: {e}");
            ExitCode::FAILURE
        }
    }
}

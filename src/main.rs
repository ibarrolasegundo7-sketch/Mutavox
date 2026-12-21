mod archivo;
mod audio;
mod microfono;
mod voz;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

pub type Resultado<T> = Result<T, Box<dyn std::error::Error>>;

/// Modulador de voz en tiempo real.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    orden: Orden,
}

#[derive(Subcommand)]
enum Orden {
    /// Modula el micrófono en vivo
    Vivo {
        #[command(flatten)]
        ajustes: Ajustes,
        /// Id del micrófono (ver `dispositivos`)
        #[arg(long)]
        entrada: Option<String>,
        /// Id de la salida (ver `dispositivos`)
        #[arg(long)]
        salida: Option<String>,
        /// Manda la voz a un micrófono virtual «Mutavox» para Discord, juegos, etc.
        #[arg(short, long, conflicts_with = "salida")]
        microfono: bool,
    },
    /// Modula una grabación WAV
    Archivo {
        origen: PathBuf,
        destino: PathBuf,
        #[command(flatten)]
        ajustes: Ajustes,
    },
    /// Lista los micrófonos y las salidas disponibles
    Dispositivos,
}

#[derive(Args, Clone, Copy)]
pub struct Ajustes {
    /// Cambio de tono en semitonos: negativo es más grave, positivo más agudo
    #[arg(short, long, default_value_t = 0.0, allow_negative_numbers = true,
          value_parser = |s: &str| rango(s, 24.0))]
    tono: f32,
    /// Cambio de formantes en semitonos: negativo agranda la garganta, positivo la achica
    #[arg(short, long, default_value_t = 0.0, allow_negative_numbers = true,
          value_parser = |s: &str| rango(s, 12.0))]
    formante: f32,
}

impl Ajustes {
    fn modulador(self, frecuencia: u32) -> voz::Modulador {
        voz::Modulador::new(
            frecuencia,
            voz::semitonos(self.tono),
            voz::semitonos(self.formante),
        )
    }
}

fn rango(texto: &str, limite: f32) -> Result<f32, String> {
    match texto.parse::<f32>() {
        Ok(v) if v.abs() <= limite => Ok(v),
        _ => Err(format!("tiene que ser un número entre -{limite} y {limite}")),
    }
}

fn main() -> ExitCode {
    let resultado = match Cli::parse().orden {
        Orden::Vivo { ajustes, entrada, salida, microfono } => {
            let destino = if microfono {
                audio::Destino::MicrofonoVirtual
            } else {
                audio::Destino::Salida(salida.as_deref())
            };
            audio::en_vivo(ajustes, entrada.as_deref(), destino)
        }
        Orden::Archivo { origen, destino, ajustes } => {
            archivo::convertir(ajustes, &origen, &destino)
        }
        Orden::Dispositivos => audio::listar(),
    };
    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

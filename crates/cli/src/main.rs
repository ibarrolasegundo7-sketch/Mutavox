use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Parser, Subcommand};
use mutavox_motor::voces::Libreta;
use mutavox_motor::{
    Controles, Destino, FORMANTE_MAX, Resultado, Sesion, TONO_MAX, Voz, archivo, dispositivos,
};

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
    /// Lista las voces armadas y las guardadas
    Voces,
    /// Lista los micrófonos y las salidas disponibles
    Dispositivos,
}

/// Los valores sueltos se aplican encima de la voz elegida.
#[derive(Args)]
struct Ajustes {
    /// Voz de partida (ver `voces`)
    #[arg(short, long)]
    voz: Option<String>,
    /// Tono en semitonos: negativo es más grave, positivo más agudo
    #[arg(short, long, allow_negative_numbers = true,
          value_parser = |s: &str| rango(s, -TONO_MAX, TONO_MAX))]
    tono: Option<f32>,
    /// Formantes en semitonos: negativo agranda la garganta, positivo la achica
    #[arg(short, long, allow_negative_numbers = true,
          value_parser = |s: &str| rango(s, -FORMANTE_MAX, FORMANTE_MAX))]
    formante: Option<f32>,
    /// Efecto robot, de 0 a 100
    #[arg(long, value_parser = |s: &str| rango(s, 0.0, 100.0))]
    robot: Option<f32>,
    /// Eco, de 0 a 100
    #[arg(long, value_parser = |s: &str| rango(s, 0.0, 100.0))]
    eco: Option<f32>,
}

impl Ajustes {
    fn voz(&self) -> Resultado<Voz> {
        let base = match &self.voz {
            Some(nombre) => buscar(&Libreta::abrir()?, nombre)?,
            None => Voz::default(),
        };
        Ok(Voz {
            tono: self.tono.unwrap_or(base.tono),
            formante: self.formante.unwrap_or(base.formante),
            robot: self.robot.map_or(base.robot, |r| r / 100.0),
            eco: self.eco.map_or(base.eco, |e| e / 100.0),
        })
    }
}

fn buscar(libreta: &Libreta, nombre: &str) -> Resultado<Voz> {
    libreta
        .buscar(nombre)
        .ok_or_else(|| format!("no hay ninguna voz «{nombre}»; probá `mutavox voces`").into())
}

fn rango(texto: &str, min: f32, max: f32) -> Result<f32, String> {
    match texto.parse::<f32>() {
        Ok(v) if (min..=max).contains(&v) => Ok(v),
        _ => Err(format!("tiene que ser un número entre {min} y {max}")),
    }
}

fn en_vivo(voz: Voz, entrada: Option<&str>, destino: Destino) -> Resultado<()> {
    let controles = Arc::new(Controles::new(voz));
    let sesion = Sesion::abrir(controles.clone(), entrada, &destino)?;
    println!("Entrada: {}", sesion.entrada);
    println!("Salida:  {}", sesion.salida);
    println!("Demora:  {:.0} ms, más la del servidor de audio", sesion.demora_ms);
    println!(
        "{}",
        match destino {
            Destino::Salida(_) => "Usá auriculares: con parlantes se acopla el micrófono.",
            Destino::MicrofonoVirtual => "Elegí «Mutavox» como micrófono en Discord o en el juego.",
        }
    );
    println!("Escribí el nombre de una voz para cambiarla, o Enter para terminar.");
    loop {
        print!("> ");
        io::stdout().flush()?;
        let mut linea = String::new();
        io::stdin().read_line(&mut linea)?;
        if let Some(aviso) = sesion.tomar_aviso() {
            eprintln!("{aviso}");
        }
        if linea.trim().is_empty() {
            break;
        }
        match Libreta::abrir().and_then(|l| buscar(&l, linea.trim())) {
            Ok(v) => controles.fijar_voz(v),
            Err(e) => eprintln!("{e}"),
        }
    }
    drop(sesion);
    println!("Cortes de audio: {}", controles.cortes());
    Ok(())
}

fn ejecutar(orden: Orden) -> Resultado<()> {
    match orden {
        Orden::Vivo { ajustes, entrada, salida, microfono } => {
            let destino =
                if microfono { Destino::MicrofonoVirtual } else { Destino::Salida(salida) };
            en_vivo(ajustes.voz()?, entrada.as_deref(), destino)
        }
        Orden::Archivo { origen, destino, ajustes } => {
            let segundos = archivo::convertir(ajustes.voz()?, &origen, &destino)?;
            println!("{}: {segundos:.1} s", destino.display());
            Ok(())
        }
        Orden::Voces => {
            for (nombre, v) in Libreta::abrir()?.todas() {
                println!(
                    "{nombre:<24} tono {:>+5.1}  formante {:>+5.1}  robot {:>3.0}  eco {:>3.0}",
                    v.tono,
                    v.formante,
                    v.robot * 100.0,
                    v.eco * 100.0
                );
            }
            Ok(())
        }
        Orden::Dispositivos => {
            let (entradas, salidas) = dispositivos()?;
            for (titulo, lista) in [("Entradas", entradas), ("Salidas", salidas)] {
                println!("{titulo}:");
                for d in lista {
                    println!("  {}\n      {}", d.nombre, d.id);
                }
            }
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match ejecutar(Cli::parse().orden) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

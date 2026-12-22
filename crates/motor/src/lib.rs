//! Motor de Mutavox: lo usan por igual la terminal, la app y lo que venga después.

pub mod archivo;
mod audio;
pub mod clones;
mod controles;
pub mod frase;
mod grabacion;
mod microfono;
pub mod voces;

pub use audio::{Destino, Dispositivo, Sesion, dispositivos};
pub use controles::Controles;
pub use mutavox_voz::{FORMANTE_MAX, TONO_MAX, VOCES, Voz};

pub type Resultado<T> = Result<T, Box<dyn std::error::Error>>;

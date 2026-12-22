//! Procesamiento de voz de Mutavox. No depende del audio del sistema, así que
//! también puede compilarse para el navegador.

mod eco;
mod modulador;

pub use modulador::Modulador;
use serde::{Deserialize, Serialize};

pub const TONO_MAX: f32 = 24.0;
pub const FORMANTE_MAX: f32 = 12.0;

/// Cómo tiene que sonar la voz.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voz {
    /// Semitonos. Negativo es más grave.
    pub tono: f32,
    /// Semitonos. Negativo es una garganta más grande.
    pub formante: f32,
    /// De 0 a 1: cuánto se aplana la entonación.
    pub robot: f32,
    /// De 0 a 1.
    pub eco: f32,
}

impl Voz {
    pub const fn new(tono: f32, formante: f32) -> Self {
        Self { tono, formante, robot: 0.0, eco: 0.0 }
    }

    /// Lleva todo a los rangos admitidos; lo que no es un número pasa a cero.
    pub fn acotada(self) -> Self {
        let c = |v: f32, min: f32, max: f32| if v.is_finite() { v.clamp(min, max) } else { 0.0 };
        Self {
            tono: c(self.tono, -TONO_MAX, TONO_MAX),
            formante: c(self.formante, -FORMANTE_MAX, FORMANTE_MAX),
            robot: c(self.robot, 0.0, 1.0),
            eco: c(self.eco, 0.0, 1.0),
        }
    }
}

/// Voces armadas, en el orden en que se muestran.
pub const VOCES: [(&str, Voz); 6] = [
    ("Tu voz", Voz::new(0.0, 0.0)),
    ("Monstruo", Voz::new(-8.0, -6.0)),
    ("Locutor", Voz::new(-4.0, -1.5)),
    ("Ardilla", Voz::new(9.0, 7.0)),
    ("Gigante", Voz::new(-2.5, -9.0)),
    ("Duende", Voz::new(3.0, 8.5)),
];

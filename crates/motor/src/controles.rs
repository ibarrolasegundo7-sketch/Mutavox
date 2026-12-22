//! Estado compartido entre las interfaces y los hilos de audio.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use mutavox_voz::Voz;

use crate::frase::Toma;

#[derive(Default)]
pub struct Controles {
    /// Los cuatro valores de la voz, como bits de f32. Se leen por separado: una
    /// lectura a mitad de un cambio dura un bloque (5 ms) y no se nota.
    voz: [AtomicU32; 4],
    silencio: AtomicBool,
    nivel: AtomicU32,
    pub(crate) cortes: AtomicU32,
    /// Frase generada que ocupa el lugar del micrófono. El hilo de audio solo la
    /// mira con `try_lock`, así que nunca espera; y no la libera, solo la usa.
    toma: Mutex<Option<Arc<Toma>>>,
}

impl Controles {
    pub fn new(voz: Voz) -> Self {
        let nuevo = Self::default();
        nuevo.fijar_voz(voz);
        nuevo
    }

    pub fn voz(&self) -> Voz {
        let [tono, formante, robot, eco] =
            [0, 1, 2, 3].map(|i| f32::from_bits(self.voz[i].load(Relaxed)));
        Voz { tono, formante, robot, eco }
    }

    pub fn fijar_voz(&self, voz: Voz) {
        let v = voz.acotada();
        for (lugar, valor) in self.voz.iter().zip([v.tono, v.formante, v.robot, v.eco]) {
            lugar.store(valor.to_bits(), Relaxed);
        }
    }

    pub fn silenciado(&self) -> bool {
        self.silencio.load(Relaxed)
    }

    pub fn silenciar(&self, si: bool) {
        self.silencio.store(si, Relaxed);
    }

    /// Volumen (RMS, de 0 a 1) de lo último que entró por el micrófono.
    pub fn nivel(&self) -> f32 {
        f32::from_bits(self.nivel.load(Relaxed))
    }

    pub(crate) fn fijar_nivel(&self, nivel: f32) {
        self.nivel.store(nivel.to_bits(), Relaxed);
    }

    /// Veces que la salida se quedó sin audio.
    pub fn cortes(&self) -> u32 {
        self.cortes.load(Relaxed)
    }

    /// Manda una frase por donde sale la voz. Mientras suena, el micrófono se calla.
    pub fn decir(&self, toma: Arc<Toma>) {
        if let Ok(mut lugar) = self.toma.lock() {
            *lugar = Some(toma);
        }
    }

    /// Suma la frase en curso a `salida`, si hay una. Solo para el hilo de audio.
    pub(crate) fn sumar_frase(&self, salida: &mut [f32]) {
        if let Ok(lugar) = self.toma.try_lock()
            && let Some(toma) = lugar.as_ref()
        {
            toma.sumar(salida);
        }
    }

    pub(crate) fn diciendo(&self) -> bool {
        self.toma.try_lock().is_ok_and(|t| t.as_ref().is_some_and(|t| !t.terminada()))
    }
}

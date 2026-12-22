//! Eco con repeticiones que se van apagando y perdiendo brillo.

const DEMORA_S: f32 = 0.24;

pub struct Eco {
    memoria: Vec<f32>,
    pos: usize,
    opaca: f32,
    cantidad: f32,
    /// Cuánto se acerca la cantidad a su objetivo en cada muestra.
    paso: f32,
}

impl Eco {
    pub fn new(frecuencia: f32) -> Self {
        Self {
            memoria: vec![0.0; (frecuencia * DEMORA_S) as usize],
            pos: 0,
            opaca: 0.0,
            cantidad: 0.0,
            paso: 1.0 / (0.02 * frecuencia),
        }
    }

    pub fn procesar(&mut self, x: f32, objetivo: f32) -> f32 {
        self.cantidad += (objetivo - self.cantidad) * self.paso;
        let repeticion = self.memoria[self.pos];
        self.opaca += (repeticion - self.opaca) * 0.4;
        // El tope evita que un número minúsculo quede dando vueltas para siempre.
        let vuelta = if self.opaca.abs() < 1e-8 { 0.0 } else { self.opaca };
        self.memoria[self.pos] = x + 0.55 * self.cantidad * vuelta;
        self.pos = (self.pos + 1) % self.memoria.len();
        x + 0.6 * self.cantidad * vuelta
    }
}

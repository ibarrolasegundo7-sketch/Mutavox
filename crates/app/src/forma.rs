//! La forma que representa la voz: su tamaño es la garganta, sus ondas el tono.

use std::f32::consts::TAU;

use eframe::egui::{Color32, Mesh, Painter, Pos2, Shape, Stroke, pos2};

pub struct Forma {
    pub centro: Pos2,
    pub radio: f32,
    /// Cantidad de ondas del contorno; puede no ser entera mientras cambia.
    pub ondas: f32,
    /// Profundidad de las ondas, como fracción del radio.
    pub amplitud: f32,
    pub fase: f32,
    /// De 0 (curva) a 1 (polígono).
    pub robot: f32,
}

impl Forma {
    pub fn contorno(&self, escala: f32) -> Vec<Pos2> {
        let lados = (120.0 * (8.0f32 / 120.0).powf(self.robot)).round() as usize;
        let (k, mezcla) = (self.ondas.floor(), self.ondas.fract());
        (0..lados)
            .map(|i| {
                let a = i as f32 / lados as f32 * TAU - TAU / 16.0;
                let onda = (1.0 - mezcla) * (k * a + self.fase).sin()
                    + mezcla * ((k + 1.0) * a + self.fase).sin();
                let r = self.radio * escala * (1.0 + self.amplitud * onda);
                pos2(self.centro.x + r * a.cos(), self.centro.y + r * a.sin())
            })
            .collect()
    }

    pub fn pintar(&self, pintor: &Painter, color: Color32, eco: f32) {
        for (escala, fuerza) in [(1.6, 0.45), (1.3, 0.75)] {
            if eco > 0.0 {
                let linea = Stroke::new(1.5, color.gamma_multiply(eco * fuerza));
                pintor.add(Shape::closed_line(self.contorno(escala), linea));
            }
        }
        // Abanico desde el centro: sirve aunque el contorno tenga entrantes.
        let borde = self.contorno(1.0);
        let mut malla = Mesh::default();
        malla.colored_vertex(self.centro, color);
        for p in &borde {
            malla.colored_vertex(*p, color);
        }
        let n = borde.len() as u32;
        for i in 0..n {
            malla.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        pintor.add(malla);
        pintor.add(Shape::closed_line(borde, Stroke::new(1.5, color)));
    }
}

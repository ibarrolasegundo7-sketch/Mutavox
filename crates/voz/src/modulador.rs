//! Cambio de tono y de formantes con TD-PSOLA, escrito desde cero.
//!
//! La voz sonora es una sucesión de pulsos casi iguales, uno por cada ciclo de
//! las cuerdas vocales. El algoritmo:
//!
//! 1. mide el período de la voz (YIN);
//! 2. marca un punto por ciclo en la entrada, siempre en la misma fase;
//! 3. recorta un "grano" de dos períodos alrededor de cada marca;
//! 4. vuelve a pegar los granos con otra separación.
//!
//! La separación entre granos define el tono. Leer cada grano más rápido o más
//! lento mueve los formantes (el tamaño aparente de la garganta). Por eso los
//! dos controles son independientes.

use std::f32::consts::PI;

use crate::Voz;
use crate::eco::Eco;

const F0_MIN: f32 = 70.0;
const F0_MAX: f32 = 500.0;
/// Por encima de este valor de YIN se considera que no hay tono (s, f, ruido).
const UMBRAL_SONORO: f32 = 0.3;
/// Primer mínimo por debajo de esto se acepta sin buscar otro mejor.
const UMBRAL_YIN: f32 = 0.12;
/// Potencia por debajo de la cual se trata como silencio (unos -66 dBFS).
const POTENCIA_MINIMA: f32 = 2.5e-7;

/// Nota fija a la que habla el robot cuando no se cambia el tono.
const F0_ROBOT: f32 = 110.0;

/// Convierte semitonos en proporción de frecuencia.
fn semitonos(st: f32) -> f32 {
    2f32.powf(st / 12.0)
}

/// Memoria circular indexada por posición absoluta en el tiempo.
struct Anillo {
    datos: Vec<f32>,
    mascara: i64,
}

impl Anillo {
    fn new(minimo: usize) -> Self {
        let largo = minimo.next_power_of_two();
        Self { datos: vec![0.0; largo], mascara: largo as i64 - 1 }
    }

    #[inline]
    fn leer(&self, i: i64) -> f32 {
        self.datos[(i & self.mascara) as usize]
    }

    #[inline]
    fn en(&mut self, i: i64) -> &mut f32 {
        &mut self.datos[(i & self.mascara) as usize]
    }

    /// Lectura entre muestras con interpolación cúbica (Hermite).
    #[inline]
    fn interpolar(&self, pos: f64) -> f32 {
        let base = pos.floor();
        let t = (pos - base) as f32;
        let i = base as i64;
        let (a, b, c, d) = (self.leer(i - 1), self.leer(i), self.leer(i + 1), self.leer(i + 2));
        let c1 = 0.5 * (c - a);
        let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        ((c3 * t + c2) * t + c1) * t + b
    }
}

/// Detector de período: YIN sobre la señal reducida, con ajuste a frecuencia completa.
struct Detector {
    factor: usize,
    ventana: usize,
    tau_min: usize,
    tau_max: usize,
    reducida: Vec<f32>,
    curva: Vec<f32>,
}

impl Detector {
    fn new(frecuencia: f32) -> Self {
        let factor = ((frecuencia / 12_000.0).round() as usize).max(1);
        let fr = frecuencia / factor as f32;
        let tau_max = (fr / F0_MIN).ceil() as usize + 1;
        let tau_min = (fr / F0_MAX).floor() as usize;
        let ventana = (fr * 0.021) as usize;
        Self {
            factor,
            ventana,
            tau_min,
            tau_max,
            reducida: vec![0.0; ventana + tau_max],
            curva: vec![0.0; tau_max + 1],
        }
    }

    /// Período en muestras de lo que suena justo antes de `fin`, o `None` si no hay tono.
    fn periodo(&mut self, entrada: &Anillo, fin: i64) -> Option<f32> {
        let f = self.factor as i64;
        let inicio = fin - self.reducida.len() as i64 * f;
        for (k, r) in self.reducida.iter_mut().enumerate() {
            let p = inicio + k as i64 * f;
            *r = (0..f).map(|j| entrada.leer(p + j)).sum::<f32>() / f as f32;
        }
        let media = self.reducida.iter().sum::<f32>() / self.reducida.len() as f32;
        let potencia = self.reducida.iter().map(|x| (x - media).powi(2)).sum::<f32>()
            / self.reducida.len() as f32;
        if potencia < POTENCIA_MINIMA {
            return None;
        }

        // Diferencia normalizada por su media acumulada.
        self.curva[0] = 1.0;
        let mut acumulada = 0.0;
        for tau in 1..=self.tau_max {
            let d: f32 = self.reducida[..self.ventana]
                .iter()
                .zip(&self.reducida[tau..])
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            acumulada += d;
            self.curva[tau] = if acumulada > 0.0 { d * tau as f32 / acumulada } else { 1.0 };
        }

        let mut mejor = self.tau_min;
        let mut tau = self.tau_min;
        while tau < self.tau_max {
            if self.curva[tau] < UMBRAL_YIN {
                while tau + 1 < self.tau_max && self.curva[tau + 1] < self.curva[tau] {
                    tau += 1;
                }
                mejor = tau;
                break;
            }
            if self.curva[tau] < self.curva[mejor] {
                mejor = tau;
            }
            tau += 1;
        }
        if self.curva[mejor] > UMBRAL_SONORO {
            return None;
        }

        // Vértice de la parábola que pasa por los tres puntos del mínimo.
        let (a, b, c) = (self.curva[mejor - 1], self.curva[mejor], self.curva[mejor + 1]);
        let curvatura = a - 2.0 * b + c;
        let ajuste =
            if curvatura > 1e-9 { (0.5 * (a - c) / curvatura).clamp(-0.5, 0.5) } else { 0.0 };
        Some((mejor as f32 + ajuste) * f as f32)
    }
}

/// Modulador de voz mono en tiempo real. No reserva memoria después de `new`.
pub struct Modulador {
    /// Proporciones: 1.0 no cambia nada, 2.0 es una octava arriba.
    tono: f32,
    formante: f32,
    robot: f32,
    cantidad_eco: f32,
    eco: Eco,
    entrada: Anillo,
    salida: Anillo,
    detector: Detector,
    periodo_max: f32,
    periodo_sordo: f32,
    periodo_robot: f32,
    latencia: i64,
    /// Cantidad de muestras recibidas.
    ahora: i64,
    /// Última marca de análisis (posición en la entrada).
    marca: i64,
    periodo: f32,
    sonoro: bool,
    /// Posición del próximo grano en la salida.
    proximo: f64,
}

impl Modulador {
    pub fn new(frecuencia: u32, voz: Voz) -> Self {
        let fr = frecuencia as f32;
        let periodo_max = (fr / F0_MIN).ceil();
        let memoria = frecuencia as usize / 4;
        let mut nuevo = Self {
            tono: 1.0,
            formante: 1.0,
            robot: 0.0,
            cantidad_eco: 0.0,
            eco: Eco::new(fr),
            entrada: Anillo::new(memoria),
            salida: Anillo::new(memoria),
            detector: Detector::new(fr),
            periodo_max,
            periodo_sordo: fr * 0.006,
            periodo_robot: fr / F0_ROBOT,
            // Medio grano de salida + medio grano de entrada + margen de la marca.
            latencia: (periodo_max * 2.3).ceil() as i64 + 8,
            ahora: 0,
            marca: 0,
            periodo: fr * 0.006,
            sonoro: false,
            proximo: 0.0,
        };
        nuevo.fijar(voz);
        nuevo
    }

    /// Cambia la voz sobre la marcha. No produce chasquidos: el tono y los formantes
    /// se aplican desde el grano siguiente, y cada grano entra y sale de a poco.
    pub fn fijar(&mut self, voz: Voz) {
        let voz = voz.acotada();
        self.tono = semitonos(voz.tono);
        self.formante = semitonos(voz.formante);
        self.robot = voz.robot;
        self.cantidad_eco = voz.eco;
    }

    /// Demora propia del algoritmo, en muestras.
    pub fn latencia(&self) -> usize {
        self.latencia as usize
    }

    /// Procesa el bloque en el lugar. Acepta cualquier tamaño.
    pub fn procesar(&mut self, bloque: &mut [f32]) {
        for x in bloque {
            *self.entrada.en(self.ahora) = if x.is_finite() { *x } else { 0.0 };
            self.ahora += 1;
            let pos = self.ahora - self.latencia;
            while self.proximo - self.periodo_max as f64 <= pos as f64 {
                self.poner_grano();
            }
            let y = self.salida.en(pos);
            let seca = std::mem::take(y);
            *x = self.eco.procesar(seca, self.cantidad_eco).clamp(-1.0, 1.0);
        }
    }

    fn poner_grano(&mut self) {
        while self.marca as f64 + self.periodo as f64 <= self.proximo {
            self.avanzar_marca();
        }

        // El ruido (s, f, aire) no tiene tono: repetir granos le daría uno artificial.
        let natural = if self.sonoro { self.periodo / self.tono } else { self.periodo };
        // El robot habla siempre en la misma nota; en el medio, la entonación se achata.
        let separacion =
            natural.powf(1.0 - self.robot) * (self.periodo_robot / self.tono).powf(self.robot);
        let medio = (self.periodo / self.formante).min(self.periodo_max);
        let ganancia = (separacion / medio).sqrt().clamp(0.4, 1.5);

        let centro = self.proximo;
        let desde = (centro - medio as f64).ceil() as i64;
        let hasta = (centro + medio as f64).floor() as i64;
        for i in desde..=hasta {
            let d = (i as f64 - centro) as f32;
            let ventana = 0.5 + 0.5 * (PI * d / medio).cos();
            let origen = self.marca as f64 + (d * self.formante) as f64;
            *self.salida.en(i) += ganancia * ventana * self.entrada.interpolar(origen);
        }
        self.proximo += separacion as f64;
    }

    fn avanzar_marca(&mut self) {
        let fin = (self.proximo as i64 + self.periodo_max as i64).min(self.ahora);
        match self.detector.periodo(&self.entrada, fin) {
            Some(p) => {
                self.periodo = p.min(self.periodo_max);
                let candidata = self.marca + self.periodo.round() as i64;
                self.marca = if self.sonoro {
                    self.alinear(candidata)
                } else {
                    self.pico_de_energia(candidata)
                };
                self.sonoro = true;
            }
            None => {
                self.periodo = self.periodo_sordo;
                self.sonoro = false;
                self.marca += self.periodo as i64;
            }
        }
    }

    /// Busca cerca de `candidata` el punto que más se parece a la marca anterior,
    /// para que todos los granos queden en la misma fase del ciclo. Un empujón
    /// chico hacia la zona con más energía evita que la ventana recorte el pulso.
    fn alinear(&self, candidata: i64) -> i64 {
        let radio = (self.periodo * 0.15) as i64;
        let medio = (self.periodo * 0.5) as i64;
        let energia_ref: f32 =
            (-medio..=medio).step_by(2).map(|k| self.entrada.leer(self.marca + k).powi(2)).sum();
        let mut mejor = (f32::MIN, candidata);
        for c in candidata - radio..=candidata + radio {
            let (mut cruz, mut energia) = (0.0f32, 0.0f32);
            for k in (-medio..=medio).step_by(2) {
                let b = self.entrada.leer(c + k);
                cruz += self.entrada.leer(self.marca + k) * b;
                energia += b * b;
            }
            let parecido = cruz / (energia * energia_ref).sqrt().max(1e-9);
            let concentracion = self.energia_local(c) / energia.max(1e-9);
            let puntaje = parecido + 0.1 * concentracion;
            if puntaje > mejor.0 {
                mejor = (puntaje, c);
            }
        }
        mejor.1
    }

    /// Al empezar un tramo sonoro no hay marca previa confiable: se usa el pulso.
    fn pico_de_energia(&self, candidata: i64) -> i64 {
        let medio = (self.periodo * 0.5) as i64;
        // Solo hacia atrás: adelante de la candidata puede no haber entrada todavía.
        (candidata - 2 * medio..=candidata)
            .max_by(|&a, &b| self.energia_local(a).total_cmp(&self.energia_local(b)))
            .unwrap_or(candidata)
    }

    /// Energía en un cuarto de período alrededor de `centro`.
    fn energia_local(&self, centro: i64) -> f32 {
        let radio = (self.periodo * 0.125) as i64;
        (centro - radio..=centro + radio)
            .step_by(4)
            .map(|i| self.entrada.leer(i).powi(2))
            .sum::<f32>()
            * 2.0
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const FR: u32 = 48_000;

    /// Vocal sintética: pulsos a `f0` que pasan por dos resonancias (formantes).
    fn vocal(f0: f32, segundos: f32) -> Vec<f32> {
        let mut fase = 0.0;
        let mut x: Vec<f32> = (0..(FR as f32 * segundos) as usize)
            .map(|_| {
                fase += f0 / FR as f32;
                if fase >= 1.0 {
                    fase -= 1.0;
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        for (f, ancho) in [(700.0, 110.0), (1200.0, 130.0)] {
            let r = (-PI * ancho / FR as f32).exp();
            let a1 = 2.0 * r * (2.0 * PI * f / FR as f32).cos();
            let (mut y1, mut y2) = (0.0, 0.0);
            for m in &mut x {
                let y = *m + a1 * y1 - r * r * y2;
                y2 = y1;
                y1 = y;
                *m = y;
            }
        }
        let pico = x.iter().fold(0f32, |a, b| a.max(b.abs()));
        x.iter().map(|m| 0.5 * m / pico).collect()
    }

    /// Voz a partir de proporciones.
    fn voz(tono: f32, formante: f32) -> Voz {
        Voz::new(12.0 * tono.log2(), 12.0 * formante.log2())
    }

    fn pasar(x: &[f32], tono: f32, formante: f32) -> Vec<f32> {
        let mut y = x.to_vec();
        Modulador::new(FR, voz(tono, formante)).procesar(&mut y);
        y
    }

    /// Amplitud en una frecuencia, medida por fuera del detector del módulo.
    fn amplitud(x: &[f32], f: f32) -> f32 {
        let n = x.len() as f64;
        let (mut re, mut im) = (0f64, 0f64);
        for (i, &m) in x.iter().enumerate() {
            let v = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
            let a = std::f64::consts::TAU * f as f64 * i as f64 / FR as f64;
            re += m as f64 * v * a.cos();
            im += m as f64 * v * a.sin();
        }
        (4.0 * (re * re + im * im).sqrt() / n) as f32
    }

    /// Fracción de la energía que cae en los armónicos de `f0`.
    fn pureza(x: &[f32], f0: f32) -> f32 {
        let total = x.iter().map(|m| m * m).sum::<f32>() / x.len() as f32;
        let armonicos: f32 =
            (1..=(6000.0 / f0) as usize).map(|k| amplitud(x, f0 * k as f32).powi(2) / 2.0).sum();
        armonicos / total
    }

    fn centro_espectral(x: &[f32], f0: f32) -> f32 {
        let (mut num, mut den) = (0.0, 0.0);
        for k in 1..=(6000.0 / f0) as usize {
            let e = amplitud(x, f0 * k as f32).powi(2);
            num += e * f0 * k as f32;
            den += e;
        }
        num / den
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|m| m * m).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn el_tono_cambia_lo_pedido() {
        for f0 in [90.0, 130.0, 220.0] {
            let x = vocal(f0, 1.5);
            for st in [-12.0, -5.0, 0.0, 4.0, 7.0, 12.0] {
                let y = pasar(&x, semitonos(st), 1.0);
                let tramo = &y[24_000..];
                let p = pureza(tramo, f0 * semitonos(st));
                let nivel = 20.0 * (rms(tramo) / rms(&x[24_000..])).log10();
                println!("f0={f0} st={st}: pureza={p:.3} nivel={nivel:+.1} dB");
                assert!(p > 0.9, "f0={f0} st={st} pureza={p}");
                // Con pocos armónicos, el nivel depende de si alguno cae sobre un formante.
                let limite = if f0 < 200.0 { 3.5 } else { 5.0 };
                assert!(nivel.abs() < limite, "f0={f0} st={st} nivel={nivel}");
            }
        }
    }

    #[test]
    fn tono_y_formantes_son_independientes() {
        let x = vocal(120.0, 1.5);
        let base = centro_espectral(&x[24_000..], 120.0);

        let y = pasar(&x, 1.0, 1.3);
        assert!(pureza(&y[24_000..], 120.0) > 0.9);
        let c = centro_espectral(&y[24_000..], 120.0) / base;
        println!("formante x1.3 -> centro x{c:.2}");
        assert!((1.15..1.45).contains(&c), "{c}");

        let y = pasar(&x, 1.5, 1.0);
        let c = centro_espectral(&y[24_000..], 180.0) / base;
        println!("tono x1.5 -> centro x{c:.2}");
        assert!((0.85..1.15).contains(&c), "{c}");
    }

    #[test]
    fn sin_cambios_devuelve_la_misma_voz() {
        let x = vocal(130.0, 1.0);
        let l = Modulador::new(FR, voz(1.0, 1.0)).latencia();
        let y = pasar(&x, 1.0, 1.0);
        // La salida puede quedar corrida hasta un ciclo respecto de la latencia nominal.
        let e = (l - 370..l + 370)
            .map(|d| {
                let error: Vec<f32> = (24_000..47_000).map(|i| y[i] - x[i - d]).collect();
                rms(&error) / rms(&x[24_000..])
            })
            .fold(f32::MAX, f32::min);
        println!("error relativo {e:.4}");
        assert!(e < 0.1, "{e}");
    }

    #[test]
    fn el_tamano_del_bloque_no_importa() {
        let x = vocal(130.0, 0.5);
        let entero = pasar(&x, 1.5, 1.2);
        let mut partido = x.clone();
        let mut m = Modulador::new(FR, voz(1.5, 1.2));
        for (i, resto) in partido.chunks_mut(37).enumerate() {
            let corte = i % resto.len();
            let (a, b) = resto.split_at_mut(corte);
            m.procesar(a);
            m.procesar(b);
        }
        assert_eq!(entero, partido);
    }

    #[test]
    fn silencio_y_valores_invalidos() {
        assert!(pasar(&vec![0.0; 24_000], 2.0, 0.5).iter().all(|&m| m == 0.0));
        let y = pasar(&vec![f32::NAN; 24_000], 0.5, 2.0);
        assert!(y.iter().all(|m| m.is_finite()));
    }

    #[test]
    fn el_ruido_conserva_el_nivel_en_todos_los_extremos() {
        let mut s = 1u32;
        let x: Vec<f32> = (0..48_000)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                0.2 * (s as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect();
        for (t, f) in [(0.25, 0.5), (4.0, 2.0), (0.25, 2.0), (4.0, 0.5), (1.0, 1.0)] {
            let y = pasar(&x, t, f);
            let nivel = 20.0 * (rms(&y[8000..]) / rms(&x)).log10();
            println!("ruido tono={t} formante={f}: {nivel:+.1} dB");
            assert!(nivel.abs() < 6.0, "{nivel}");
        }
    }

    #[test]
    fn el_robot_habla_en_una_sola_nota() {
        for f0 in [100.0, 150.0, 210.0] {
            let mut y = vocal(f0, 1.5);
            Modulador::new(FR, Voz { robot: 1.0, ..Voz::default() }).procesar(&mut y);
            let p = pureza(&y[24_000..], F0_ROBOT);
            println!("robot f0={f0}: pureza en 110 Hz={p:.3}");
            assert!(p > 0.9, "f0={f0} pureza={p}");
        }
    }

    #[test]
    fn el_eco_repite_y_se_apaga() {
        let mut y = vocal(130.0, 0.3);
        y.resize(FR as usize * 5, 0.0);
        let mut m = Modulador::new(FR, Voz { eco: 1.0, ..Voz::default() });
        m.procesar(&mut y);
        let tramo = |s: f32| {
            let i = (s * FR as f32) as usize + m.latencia();
            rms(&y[i..i + 4800])
        };
        let (voz, primera, segunda) = (tramo(0.1), tramo(0.4), tramo(0.64));
        println!("eco: voz {voz:.3}, primera {primera:.3}, segunda {segunda:.3}");
        assert!(primera > 0.3 * voz && segunda < 0.8 * primera && segunda > 0.05 * voz);
        assert!(rms(&y[y.len() - 4800..]) < 1e-3);
    }

    #[test]
    fn cambiar_la_voz_en_vivo_no_hace_chasquidos() {
        // Un chasquido es un salto mucho mayor que los de la propia voz.
        let salto = |x: &[f32]| x.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0f32, f32::max);
        let voces = [
            Voz::new(-8.0, -6.0),
            Voz { eco: 1.0, ..Voz::new(9.0, 7.0) },
            Voz { robot: 1.0, ..Voz::new(0.0, 0.0) },
            Voz::new(3.0, 8.5),
        ];
        let x = vocal(130.0, 2.0);
        let quietas = voces
            .iter()
            .map(|&v| {
                let mut y = x.clone();
                Modulador::new(FR, v).procesar(&mut y);
                salto(&y[24_000..])
            })
            .fold(0f32, f32::max);
        let mut y = x.clone();
        let mut m = Modulador::new(FR, voces[0]);
        for (i, bloque) in y.chunks_mut(256).enumerate() {
            m.fijar(voces[i / 7 % voces.len()]);
            m.procesar(bloque);
        }
        let cambiando = salto(&y[24_000..]);
        println!("salto máximo: fija {quietas:.3}, cambiando {cambiando:.3}");
        assert!(cambiando < 1.5 * quietas);
    }
}

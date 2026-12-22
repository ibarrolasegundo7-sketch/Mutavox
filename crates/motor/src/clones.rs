//! Voces clonadas: a partir de una grabación, dicen cualquier texto.
//!
//! El modelo (Pocket TTS, de Kyutai) corre en un programa aparte, solo mientras
//! hace falta: ocupa unos 700 MB y abrirlo es rápido. Nada sale de la computadora.
//! Todo queda en `~/.local/share/mutavox`.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Resultado;
use crate::frase::{FRECUENCIA, Frase};
use crate::grabacion;

pub const PAGINA_DEL_MODELO: &str = "https://huggingface.co/kyutai/pocket-tts";
pub const DESCARGA_DEL_MODELO: &str = "https://huggingface.co/kyutai/pocket-tts/resolve/\
     3e82814a68665eec246ff649b14c71331f955c06/languages/spanish/model.safetensors?download=true";
/// Letras por frase. Más largo tarda demasiado en una computadora modesta.
pub const TEXTO_MAX: usize = 600;

const HUELLA: &str = "ca87ef1aadc9280a97358a5250d8a508e15b5c10d502e8e1c1d4afd4d784de96";
const PROGRAMA: &str = "pocket-tts";
const CONFIG: &str = include_str!("../datos/es.yaml");
const TOKENIZER: &[u8] = include_bytes!("../datos/tokenizer_es.json");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clon {
    pub nombre: String,
    archivo: String,
    /// Cuándo confirmó el usuario que tiene permiso, en segundos desde 1970.
    permiso_confirmado: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estado {
    FaltaPrograma,
    FaltaModelo,
    Listo,
}

pub struct Taller {
    carpeta: PathBuf,
    clones: Vec<Clon>,
}

/// Una voz recién hecha, que todavía no está en la lista.
pub struct ClonNuevo(Clon);

impl Taller {
    pub fn abrir() -> Resultado<Self> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
            .ok_or("no encuentro tu carpeta personal")?;
        Self::abrir_en(base.join("mutavox"))
    }

    fn abrir_en(carpeta: PathBuf) -> Resultado<Self> {
        let lista = carpeta.join("clones.json");
        let clones = match fs::read_to_string(&lista) {
            Ok(texto) => serde_json::from_str(&texto)
                .map_err(|e| format!("{} está dañado: {e}", lista.display()))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("no pude leer {}: {e}", lista.display()).into()),
        };
        Ok(Self { carpeta, clones })
    }

    pub fn clones(&self) -> &[Clon] {
        &self.clones
    }

    pub fn estado(&self) -> Estado {
        if self.programa().is_none() {
            Estado::FaltaPrograma
        } else if !self.modelo().is_file() {
            Estado::FaltaModelo
        } else {
            Estado::Listo
        }
    }

    fn modelo(&self) -> PathBuf {
        self.carpeta.join("modelo/model.safetensors")
    }

    /// `pocket-tts`, junto a Mutavox o donde lo deja `scripts/instalar-pocket-tts.sh`.
    fn programa(&self) -> Option<PathBuf> {
        let junto = std::env::current_exe().ok().map(|e| e.with_file_name(PROGRAMA));
        junto.into_iter().chain([self.carpeta.join(PROGRAMA)]).find(|p| p.is_file())
    }

    /// Copia el modelo que bajó el usuario, después de comprobar que es el correcto.
    pub fn instalar_modelo(&self, origen: &Path) -> Tarea<()> {
        let (origen, destino) = (origen.to_owned(), self.modelo());
        Tarea::lanzar(move |marcha| {
            let error = |e| format!("no pude leer el archivo: {e}");
            let mut archivo = fs::File::open(&origen).map_err(error)?;
            let total = archivo.metadata().map_err(error)?.len().max(1);
            let (mut huella, mut leido) = (Sha256::new(), 0u64);
            let mut bloque = vec![0; 1 << 20];
            loop {
                marcha.seguir()?;
                let n = archivo.read(&mut bloque).map_err(error)?;
                if n == 0 {
                    break;
                }
                huella.update(&bloque[..n]);
                leido += n as u64;
                marcha.avance.store((leido * 1000 / total) as u32, Relaxed);
            }
            let huella: String = huella.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if huella != HUELLA {
                return Err("ese archivo no es el modelo en español, o se bajó incompleto".into());
            }
            if let Some(carpeta) = destino.parent() {
                fs::create_dir_all(carpeta)?;
            }
            let temporal = destino.with_extension("tmp");
            fs::copy(&origen, &temporal)?;
            fs::rename(&temporal, &destino)?;
            Ok(())
        })
    }

    /// Copia la voz de una grabación. `permiso`: la persona es el usuario o lo autorizó.
    pub fn clonar(&self, nombre: &str, audio: &Path, permiso: bool) -> Resultado<Tarea<ClonNuevo>> {
        let nombre = nombre.trim().to_owned();
        if !permiso {
            return Err("hace falta el permiso de la persona".into());
        }
        if nombre.is_empty() || nombre.chars().count() > 24 {
            return Err("el nombre tiene que tener entre 1 y 24 letras".into());
        }
        if self.clones.iter().any(|c| c.nombre.to_lowercase() == nombre.to_lowercase()) {
            return Err(format!("ya hay una voz que se llama «{nombre}»").into());
        }
        let ahora = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let archivo = format!("{:x}.safetensors", ahora.as_millis());
        let mut orden = self.orden("export-voice")?;
        let carpeta = self.carpeta.join("clones");
        let audio = audio.to_owned();
        Ok(Tarea::lanzar(move |marcha| {
            let muestras = grabacion::preparar(&audio)?;
            fs::create_dir_all(&carpeta)?;
            let limpio = carpeta.join(&archivo).with_extension("wav");
            let hecho = carpeta.join(&archivo);
            let r = Frase { muestras }.guardar(&limpio).and_then(|()| {
                marcha.correr(orden.arg(&limpio).arg(&hecho), "", |_| {})?;
                if hecho.is_file() { Ok(()) } else { Err("no se creó la voz".into()) }
            });
            // La grabación no se guarda: alcanza con la voz.
            let _ = fs::remove_file(&limpio);
            if r.is_err() {
                let _ = fs::remove_file(&hecho);
            }
            r.map(|()| ClonNuevo(Clon { nombre, archivo, permiso_confirmado: ahora.as_secs() }))
        }))
    }

    /// Suma a la lista lo que devolvió `clonar`.
    pub fn agregar(&mut self, nuevo: ClonNuevo) -> Resultado<()> {
        let mut clones = self.clones.clone();
        clones.push(nuevo.0);
        self.escribir(clones)
    }

    pub fn borrar(&mut self, nombre: &str) -> Resultado<()> {
        let (fuera, quedan): (Vec<_>, Vec<_>) =
            self.clones.iter().cloned().partition(|c| c.nombre == nombre);
        self.escribir(quedan)?;
        for c in fuera {
            fs::remove_file(self.carpeta.join("clones").join(c.archivo))?;
        }
        Ok(())
    }

    /// Genera `texto` con la voz `nombre`.
    pub fn decir(&self, nombre: &str, texto: &str) -> Resultado<Tarea<Frase>> {
        let clon = self
            .clones
            .iter()
            .find(|c| c.nombre == nombre)
            .ok_or_else(|| format!("no hay ninguna voz «{nombre}»"))?;
        let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
        if !texto.chars().any(char::is_alphanumeric) {
            return Err("escribí algo para decir".into());
        }
        if texto.chars().count() > TEXTO_MAX {
            return Err(format!("el texto puede tener hasta {TEXTO_MAX} letras").into());
        }
        let mut orden = self.orden("generate")?;
        orden.arg("--voice").arg(self.carpeta.join("clones").join(&clon.archivo));
        // El texto va por la entrada estándar para que no se vea en la lista de procesos.
        orden.args(["--text", "-", "--output-path", "-"]);
        Ok(Tarea::lanzar(move |marcha| {
            let mut datos = Vec::new();
            marcha.correr(&mut orden, &texto, |pedazo| {
                datos.extend_from_slice(pedazo);
                let muestras = datos.len().saturating_sub(ENCABEZADO) / 2;
                let ms = muestras as u64 * 1000 / FRECUENCIA as u64;
                marcha.avance.store(ms as u32, Relaxed);
            })?;
            Ok(Frase { muestras: sacar_muestras(&datos)? })
        }))
    }

    fn orden(&self, cual: &str) -> Resultado<Command> {
        let programa = self.programa().ok_or("falta el programa pocket-tts")?;
        let modelo = self.modelo();
        if !modelo.is_file() {
            return Err("falta el modelo de voz".into());
        }
        let carpeta = self.carpeta.join("modelo");
        let (tokenizer, config) = (carpeta.join("tokenizer.json"), carpeta.join("es.yaml"));
        // Las comillas y barras de una ruta se escriben en YAML igual que en JSON.
        let citar = |r: &Path| serde_json::to_string(&r.to_string_lossy());
        fs::write(&tokenizer, TOKENIZER)?;
        fs::write(
            &config,
            CONFIG
                .replace("\"{modelo}\"", &citar(&modelo)?)
                .replace("\"{tokenizer}\"", &citar(&tokenizer)?),
        )?;
        // Con menos prioridad, para que no corte la voz en vivo.
        let mut orden = Command::new("nice");
        orden.args(["-n", "10"]).arg(programa).arg(cual).arg("--quiet");
        orden.arg("--config").arg(config);
        orden.env("HF_HUB_OFFLINE", "1");
        Ok(orden)
    }

    fn escribir(&mut self, clones: Vec<Clon>) -> Resultado<()> {
        fs::create_dir_all(&self.carpeta)?;
        let lista = self.carpeta.join("clones.json");
        let temporal = lista.with_extension("json.tmp");
        fs::write(&temporal, serde_json::to_string_pretty(&clones)?)?;
        fs::rename(&temporal, &lista)?;
        self.clones = clones;
        Ok(())
    }
}

/// Bytes antes del audio en lo que entrega `pocket-tts`.
const ENCABEZADO: usize = 44;

fn sacar_muestras(datos: &[u8]) -> Resultado<Vec<f32>> {
    let frecuencia = datos.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    if !datos.starts_with(b"RIFF") || frecuencia != Some(FRECUENCIA) {
        return Err("pocket-tts devolvió un audio que no entiendo".into());
    }
    let muestras: Vec<f32> = datos[ENCABEZADO.min(datos.len())..]
        .as_chunks()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
        .collect();
    if muestras.iter().all(|m| *m == 0.0) {
        return Err("no salió ningún sonido; probá con otro texto".into());
    }
    Ok(muestras)
}

/// Trabajo largo en otro hilo. Al soltarla se cancela.
pub struct Tarea<T> {
    marcha: Arc<Marcha>,
    fin: mpsc::Receiver<Result<T, String>>,
}

#[derive(Default)]
struct Marcha {
    avance: AtomicU32,
    cancelada: AtomicBool,
    hijo: Mutex<Option<Child>>,
}

impl<T: Send + 'static> Tarea<T> {
    fn lanzar(trabajo: impl FnOnce(&Marcha) -> Resultado<T> + Send + 'static) -> Self {
        let marcha = Arc::new(Marcha::default());
        let (aviso, fin) = mpsc::channel();
        let propia = marcha.clone();
        std::thread::spawn(move || {
            let _ = aviso.send(trabajo(&propia).map_err(|e| e.to_string()));
        });
        Self { marcha, fin }
    }
}

impl<T> Tarea<T> {
    /// El resultado, cuando está.
    pub fn terminar(&self) -> Option<Result<T, String>> {
        match self.fin.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("se interrumpió el trabajo".into())),
        }
    }

    /// Al decir, milisegundos de audio listos; al instalar, milésimos del archivo.
    pub fn avance(&self) -> u32 {
        self.marcha.avance.load(Relaxed)
    }
}

impl<T> Drop for Tarea<T> {
    fn drop(&mut self) {
        self.marcha.cancelada.store(true, Relaxed);
        if let Ok(mut hijo) = self.marcha.hijo.lock()
            && let Some(hijo) = hijo.as_mut()
        {
            let _ = hijo.kill();
        }
    }
}

impl Marcha {
    fn seguir(&self) -> Resultado<()> {
        if self.cancelada.load(Relaxed) { Err("cancelado".into()) } else { Ok(()) }
    }

    /// Corre un programa hasta el final y entrega lo que va escribiendo.
    fn correr(
        &self,
        orden: &mut Command,
        entrada: &str,
        mut al_leer: impl FnMut(&[u8]),
    ) -> Resultado<()> {
        orden.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut hijo = orden.spawn().map_err(|e| format!("no pude abrir pocket-tts: {e}"))?;
        let (escribir, leer, errores) = (hijo.stdin.take(), hijo.stdout.take(), hijo.stderr.take());
        *self.hijo.lock().map_err(|_| "se interrumpió el trabajo")? = Some(hijo);
        // Si se canceló justo antes, el programa todavía está vivo.
        if self.cancelada.load(Relaxed)
            && let Ok(mut h) = self.hijo.lock()
            && let Some(h) = h.as_mut()
        {
            let _ = h.kill();
        }
        // Si el programa ya terminó, escribirle falla; el motivo sale abajo.
        let _ = escribir.ok_or("sin entrada")?.write_all(entrada.as_bytes());
        let mut leer = leer.ok_or("sin salida")?;
        let mut bloque = vec![0; 16_384];
        loop {
            let n = leer.read(&mut bloque)?;
            if n == 0 {
                break;
            }
            al_leer(&bloque[..n]);
        }
        let mut motivo = String::new();
        let _ = errores.ok_or("sin errores")?.read_to_string(&mut motivo);
        let hijo = self.hijo.lock().map_err(|_| "se interrumpió el trabajo")?.take();
        let estado = hijo.ok_or("se interrumpió el trabajo")?.wait()?;
        self.seguir()?;
        if estado.success() {
            return Ok(());
        }
        let motivo = motivo.lines().last().unwrap_or("se cerró sin avisar por qué");
        Err(format!("falló pocket-tts: {}", motivo.trim_start_matches("ERROR: ")).into())
    }
}

#[cfg(test)]
mod pruebas {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    use super::*;

    /// Un taller con un `pocket-tts` de mentira, que es un script.
    fn taller(nombre: &str, script: &str) -> Taller {
        let d = std::env::temp_dir().join(format!("mutavox-{nombre}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("modelo")).unwrap();
        fs::write(d.join("modelo/model.safetensors"), "x").unwrap();
        fs::write(d.join(PROGRAMA), format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(d.join(PROGRAMA), fs::Permissions::from_mode(0o755)).unwrap();
        Taller::abrir_en(d).unwrap()
    }

    fn esperar<T>(t: &Tarea<T>) -> Result<T, String> {
        let limite = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(r) = t.terminar() {
                return r;
            }
            assert!(Instant::now() < limite, "no terminó");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Seis segundos de algo parecido a voz.
    fn grabacion(t: &Taller) -> PathBuf {
        let ruta = t.carpeta.join("yo.wav");
        let muestras = (0..6 * FRECUENCIA).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
        Frase { muestras }.guardar(&ruta).unwrap();
        ruta
    }

    #[test]
    fn clona_dice_y_borra() {
        // export-voice copia el audio; generate devuelve ese mismo archivo.
        let mut t = taller(
            "clona",
            r#"[ "$1" = export-voice ] && exec cp "$5" "$6"
               cat > "$(dirname "$0")/texto"; exec cat "$6""#,
        );
        assert_eq!(t.estado(), Estado::Listo);
        let audio = grabacion(&t);
        assert!(t.clonar("Yo", &audio, false).is_err());
        assert!(t.clonar(" ", &audio, true).is_err());
        let nuevo = esperar(&t.clonar(" Yo ", &audio, true).unwrap()).unwrap();
        t.agregar(nuevo).unwrap();
        assert!(t.clonar("yo", &audio, true).is_err());
        // Queda la voz, no la grabación.
        assert_eq!(fs::read_dir(t.carpeta.join("clones")).unwrap().count(), 1);

        assert!(t.decir("Yo", " ¿? ").is_err());
        assert!(t.decir("Otro", "hola").is_err());
        assert!(t.decir("Yo", &"a".repeat(TEXTO_MAX + 1)).is_err());
        let frase = esperar(&t.decir("Yo", "  hola,\n che ").unwrap()).unwrap();
        assert!((5.8..6.2).contains(&frase.segundos()));
        assert_eq!(fs::read_to_string(t.carpeta.join("texto")).unwrap(), "hola, che");

        let mut t = Taller::abrir_en(t.carpeta).unwrap();
        assert_eq!(t.clones()[0].nombre, "Yo");
        t.borrar("Yo").unwrap();
        assert!(t.clones().is_empty());
        assert_eq!(fs::read_dir(t.carpeta.join("clones")).unwrap().count(), 0);
        fs::remove_dir_all(t.carpeta).unwrap();
    }

    #[test]
    fn cuenta_por_que_fallo_y_se_puede_cancelar() {
        let t = taller("falla", "echo 'ERROR: no hay memoria' >&2; exit 1");
        let error = esperar(&t.clonar("Yo", &grabacion(&t), true).unwrap()).err().unwrap();
        assert_eq!(error, "falló pocket-tts: no hay memoria");
        assert_eq!(fs::read_dir(t.carpeta.join("clones")).unwrap().count(), 0);
        fs::remove_dir_all(t.carpeta).unwrap();

        let t = taller("cancela", r#"echo $$ > "$(dirname "$0")/pid"; exec sleep 30"#);
        let tarea = t.clonar("Yo", &grabacion(&t), true).unwrap();
        let pid = loop {
            match fs::read_to_string(t.carpeta.join("pid")) {
                Ok(p) if p.ends_with('\n') => break p.trim().to_owned(),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        drop(tarea);
        let limite = Instant::now() + Duration::from_secs(5);
        while Path::new("/proc").join(&pid).exists() {
            assert!(Instant::now() < limite, "sigue corriendo");
            std::thread::sleep(Duration::from_millis(5));
        }
        fs::remove_dir_all(t.carpeta).unwrap();
    }

    #[test]
    fn rechaza_otro_archivo_como_modelo() {
        let t = taller("modelo", "");
        fs::remove_file(t.modelo()).unwrap();
        assert_eq!(t.estado(), Estado::FaltaModelo);
        assert!(esperar(&t.instalar_modelo(&t.carpeta.join(PROGRAMA))).is_err());
        assert_eq!(t.estado(), Estado::FaltaModelo);
        fs::remove_dir_all(t.carpeta).unwrap();
    }
}

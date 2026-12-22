//! Voces guardadas por el usuario, en `~/.config/mutavox/voces.json`.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use mutavox_voz::{VOCES, Voz};
use serde::{Deserialize, Serialize};

use crate::Resultado;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VozGuardada {
    pub nombre: String,
    #[serde(flatten)]
    pub voz: Voz,
}

pub struct Libreta {
    ruta: PathBuf,
    guardadas: Vec<VozGuardada>,
}

impl Libreta {
    pub fn abrir() -> Resultado<Self> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
            .ok_or("no encuentro tu carpeta personal")?;
        Self::abrir_en(base.join("mutavox/voces.json"))
    }

    fn abrir_en(ruta: PathBuf) -> Resultado<Self> {
        let guardadas = match fs::read_to_string(&ruta) {
            Ok(texto) => serde_json::from_str(&texto)
                .map_err(|e| format!("{} está dañado: {e}", ruta.display()))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("no pude leer {}: {e}", ruta.display()).into()),
        };
        Ok(Self { ruta, guardadas })
    }

    pub fn guardadas(&self) -> &[VozGuardada] {
        &self.guardadas
    }

    /// Todas las voces: primero las armadas, después las guardadas.
    pub fn todas(&self) -> impl Iterator<Item = (&str, Voz)> {
        VOCES.into_iter().chain(self.guardadas.iter().map(|g| (g.nombre.as_str(), g.voz)))
    }

    /// Busca por nombre, sin distinguir mayúsculas.
    pub fn buscar(&self, nombre: &str) -> Option<Voz> {
        let clave = nombre.trim().to_lowercase();
        self.todas().find(|(n, _)| n.to_lowercase() == clave).map(|(_, v)| v)
    }

    pub fn guardar(&mut self, nombre: &str, voz: Voz) -> Resultado<()> {
        let nombre = nombre.trim();
        if nombre.is_empty() || nombre.chars().count() > 24 {
            return Err("el nombre tiene que tener entre 1 y 24 letras".into());
        }
        if self.buscar(nombre).is_some() {
            return Err(format!("ya hay una voz que se llama «{nombre}»").into());
        }
        let mut nuevas = self.guardadas.clone();
        nuevas.push(VozGuardada { nombre: nombre.to_owned(), voz: voz.acotada() });
        self.escribir(nuevas)
    }

    pub fn borrar(&mut self, nombre: &str) -> Resultado<()> {
        let nuevas = self.guardadas.iter().filter(|g| g.nombre != nombre).cloned().collect();
        self.escribir(nuevas)
    }

    fn escribir(&mut self, nuevas: Vec<VozGuardada>) -> Resultado<()> {
        if let Some(carpeta) = self.ruta.parent() {
            fs::create_dir_all(carpeta)?;
        }
        // Se escribe aparte y se renombra: un corte de luz no deja el archivo a medias.
        let temporal = self.ruta.with_extension("json.tmp");
        fs::write(&temporal, serde_json::to_string_pretty(&nuevas)?)?;
        fs::rename(&temporal, &self.ruta)?;
        self.guardadas = nuevas;
        Ok(())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn ruta(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mutavox-{nombre}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d.join("voces.json")
    }

    #[test]
    fn guarda_busca_y_borra() {
        let r = ruta("guarda");
        let v = Voz { eco: 0.4, ..Voz::new(-5.0, 2.5) };
        let mut l = Libreta::abrir_en(r.clone()).unwrap();
        l.guardar("  Villano cansado ", v).unwrap();
        assert!(l.guardar("villano CANSADO", v).is_err());
        assert!(l.guardar("Monstruo", v).is_err());
        assert!(l.guardar("  ", v).is_err());

        let mut l = Libreta::abrir_en(r.clone()).unwrap();
        assert_eq!(l.buscar("villano cansado"), Some(v));
        assert_eq!(l.buscar("ardilla"), Some(VOCES[3].1));
        l.borrar("Villano cansado").unwrap();
        assert!(Libreta::abrir_en(r.clone()).unwrap().guardadas().is_empty());
        fs::remove_dir_all(r.parent().unwrap()).unwrap();
    }

    #[test]
    fn un_archivo_danado_da_error_y_no_se_pisa() {
        let r = ruta("danado");
        fs::create_dir_all(r.parent().unwrap()).unwrap();
        fs::write(&r, "[{").unwrap();
        assert!(Libreta::abrir_en(r.clone()).is_err());
        assert_eq!(fs::read_to_string(&r).unwrap(), "[{");
        fs::remove_dir_all(r.parent().unwrap()).unwrap();
    }
}

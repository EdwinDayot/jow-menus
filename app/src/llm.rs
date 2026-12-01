//! Modèle de langage local (Ollama) : installation, téléchargement des modèles, et conversion
//! des quantités que Jow ne sait pas lire (« 1 bloc de tofu » → 200 g).

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store;

const HOST: &str = "http://localhost:11434";
const SETTINGS: &str = "llm.json";

/// Modèles proposés : (nom Ollama, libellé, taille et remarque).
pub const SUGGESTED: [(&str, &str, &str); 4] = [
    ("gemma3:4b", "Gemma 3 · 4B", "3,3 Go · rapide, se trompe plus souvent sur les poids"),
    ("gemma3:12b", "Gemma 3 · 12B", "8,1 Go · bon équilibre"),
    ("qwen3:8b", "Qwen 3 · 8B", "5,2 Go · bon en réponses structurées"),
    ("qwen3:14b", "Qwen 3 · 14B", "9,3 Go · le plus précis, plus lent"),
];

/// Modèle choisi pour convertir les quantités ; `None` : pas de conversion.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub model: Option<String>,
}

impl Settings {
    pub fn load() -> Self {
        store::read_json(SETTINGS).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        store::write_json(SETTINGS, self)
    }
}

#[derive(Clone)]
pub struct Installed {
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone)]
pub enum Status {
    /// Ni l'app Ollama ni la commande `ollama`.
    Missing,
    /// Installé mais le serveur ne répond pas.
    Stopped,
    Running(Vec<Installed>),
}

fn http(timeout: Duration) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .expect("client HTTP")
}

const BREWS: [&str; 2] = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"];
const BINARIES: [&str; 2] = ["/opt/homebrew/bin/ollama", "/usr/local/bin/ollama"];
const APP: &str = "/Applications/Ollama.app";

fn brew() -> Option<&'static str> {
    BREWS.into_iter().find(|p| Path::new(p).exists())
}

/// Homebrew présent : l'app peut installer Ollama elle-même.
pub fn can_install() -> bool {
    brew().is_some()
}

pub fn status() -> Status {
    match http(Duration::from_secs(2))
        .get(format!("{HOST}/api/tags"))
        .send()
        .and_then(|r| r.json::<Value>())
    {
        Ok(tags) => Status::Running(
            tags["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(Installed {
                        name: m["name"].as_str()?.to_string(),
                        bytes: m["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect(),
        ),
        Err(_) if Path::new(APP).exists() || BINARIES.iter().any(|b| Path::new(b).exists()) => {
            Status::Stopped
        }
        Err(_) => Status::Missing,
    }
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program} : {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("échec")
            .to_string())
    }
}

/// Démarre le serveur Ollama et attend qu'il réponde.
pub fn start() -> Result<(), String> {
    if Path::new(APP).exists() {
        run("/usr/bin/open", &["-a", "Ollama"])?;
    } else {
        run(brew().ok_or("Homebrew introuvable")?, &["services", "start", "ollama"])?;
    }
    for _ in 0..30 {
        if matches!(status(), Status::Running(_)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("Ollama ne répond pas après son démarrage.".into())
}

/// Installe Ollama avec Homebrew puis le démarre.
pub fn install() -> Result<(), String> {
    run(brew().ok_or("Homebrew introuvable")?, &["install", "ollama"])?;
    start()
}

/// Télécharge un modèle ; `progress` reçoit (octets reçus, total).
pub fn pull(model: &str, progress: impl Fn(u64, u64)) -> Result<(), String> {
    let resp = http(Duration::from_secs(6 * 3600))
        .post(format!("{HOST}/api/pull"))
        .json(&json!({ "model": model, "stream": true }))
        .send()
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Ollama : HTTP {}", resp.status().as_u16()));
    }
    for line in BufReader::new(resp).lines() {
        let event: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if let Some(e) = event["error"].as_str() {
            return Err(e.to_string());
        }
        if let (Some(done), Some(total)) = (event["completed"].as_u64(), event["total"].as_u64()) {
            progress(done, total);
        }
        if event["status"] == "success" {
            return Ok(());
        }
    }
    Err("téléchargement interrompu".into())
}

pub fn delete(model: &str) -> Result<(), String> {
    let resp = http(Duration::from_secs(30))
        .delete(format!("{HOST}/api/delete"))
        .json(&json!({ "model": model }))
        .send()
        .map_err(|e| e.to_string())?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("Ollama : HTTP {}", resp.status().as_u16()))
    }
}

/// Réponse JSON du modèle à `prompt`, contrainte par `schema` ; `None` si illisible.
/// Erreur si Ollama ne répond pas ou refuse le modèle.
pub fn chat_json(model: &str, prompt: &str, schema: &Value) -> Result<Option<Value>, String> {
    let resp: Value = http(Duration::from_secs(120))
        .post(format!("{HOST}/api/chat"))
        .json(&json!({
            "model": model,
            "stream": false,
            "think": false,
            "format": schema,
            "options": {"temperature": 0},
            "messages": [{"role": "user", "content": prompt}],
        }))
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("modèle local : {e}"))?;
    if let Some(e) = resp["error"].as_str() {
        return Err(format!("modèle local : {e}"));
    }
    Ok(serde_json::from_str(resp["message"]["content"].as_str().unwrap_or("")).ok())
}

/// Nom affiché d'une unité Jow (le modèle répond mieux en grammes qu'en kilogrammes).
fn prompt_unit(jow: &str) -> &str {
    match jow {
        "Kilogramme" => "g",
        "Litre" => "ml",
        u => u,
    }
}

/// Quantité totale de `line` exprimée dans une unité Jow de `units` : (quantité, unité Jow).
/// `None` si le modèle ne donne pas de réponse exploitable.
pub fn convert(
    model: &str,
    line: &str,
    ingredient: &str,
    units: &[String],
) -> Result<Option<(f64, String)>, String> {
    // Grammes et millilitres d'abord : le modèle s'y trompe moins qu'en cuillères.
    let mut shown: Vec<&str> = units.iter().map(|u| prompt_unit(u)).collect();
    shown.sort_by_key(|u| !matches!(*u, "g" | "ml"));
    let prompt = format!(
        "Ligne d'ingrédient d'une recette : « {line} ». Ingrédient : « {ingredient} ».\n\
         Exprime cette quantité dans une de ces unités : {} (g = grammes, ml = millilitres).\n\
         Étapes : unite_de_la_recette = l'unité écrite dans la ligne (bloc, morceau, poignée…) ; \
         nombre = combien il y en a ; quantite_par_unite_de_la_recette = ce que pèse ou mesure UNE \
         seule de ces unités dans l'unité choisie, d'après les tailles courantes en supermarché en France.\n\
         Exemples : « 1 sachet de levure » → 11 g ; « 1 brique de crème » → 200 ml ; \
         « 3 morceaux de sucre » → 3 × 6 g.",
        shown.join(", ")
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "unite_de_la_recette": {"type": "string"},
            "nombre": {"type": "number"},
            "unite": {"type": "string", "enum": shown},
            "quantite_par_unite_de_la_recette": {"type": "number"},
        },
        "required": ["unite_de_la_recette", "nombre", "unite", "quantite_par_unite_de_la_recette"],
    });
    let Some(answer) = chat_json(model, &prompt, &schema)? else {
        return Ok(None);
    };
    let (Some(count), Some(each), Some(unit)) = (
        answer["nombre"].as_f64(),
        answer["quantite_par_unite_de_la_recette"].as_f64(),
        answer["unite"].as_str(),
    ) else {
        return Ok(None);
    };
    let Some(jow) = units.iter().find(|u| prompt_unit(u) == unit) else {
        return Ok(None);
    };
    let factor = if prompt_unit(jow) != jow { 0.001 } else { 1.0 };
    let total = count * each * factor;
    // Garde-fou : plus de 5 kg, 5 L ou 10 cuillères, pièces… pour une seule ligne, c'est une
    // erreur du modèle.
    let limit = if factor == 1.0 { 10.0 } else { 5.0 };
    let plausible = total > 0.0 && total.is_finite() && total <= limit;
    Ok(plausible.then(|| (total, jow.clone())))
}

pub enum Progress {
    Message(String),
    Step(u64, u64),
    Done(Result<Status, String>),
}

/// Action longue lancée depuis la fenêtre du modèle local, suivie d'un nouvel état.
pub fn run_job(job: Job, tx: Sender<Progress>) {
    let result = match job {
        Job::Refresh => Ok(()),
        Job::Install => {
            let _ = tx.send(Progress::Message("Installation d'Ollama…".into()));
            install()
        }
        Job::Start => {
            let _ = tx.send(Progress::Message("Démarrage d'Ollama…".into()));
            start()
        }
        Job::Pull(model) => {
            let _ = tx.send(Progress::Message(format!("Téléchargement de {model}…")));
            pull(&model, |done, total| {
                let _ = tx.send(Progress::Step(done, total));
            })
        }
        Job::Delete(model) => delete(&model),
    };
    let _ = tx.send(Progress::Done(result.map(|_| status())));
}

pub enum Job {
    Refresh,
    Install,
    Start,
    Pull(String),
    Delete(String),
}

#[cfg(test)]
mod tests {
    /// Conversion réelle avec le modèle installé : `cargo test convert_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn convert_real() {
        let model = super::Settings::load().model.unwrap_or("gemma3:4b".into());
        for (line, ing, units) in [
            ("1 bloc de tofu nature", "Tofu (nature)", vec!["Kilogramme"]),
            ("1 poignée d'amandes entières", "Amandes (entières)", vec!["Kilogramme"]),
            ("1 paquet de nouilles chinoises", "Nouilles chinoises (aux œufs)", vec!["Kilogramme"]),
        ] {
            let units: Vec<String> = units.into_iter().map(String::from).collect();
            let got = super::convert(&model, line, ing, &units).expect("Ollama");
            println!("{line} → {got:?}");
            assert!(got.is_some_and(|(q, _)| q > 0.0));
        }
    }
}

//! Catalogue de recettes : chaque recette est gardée en entier (full/<id>.json.gz),
//! et catalog-v4.json en est l'extrait utile au générateur, reconstruit sans réseau.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::jow::{ApiError, Client};
use crate::store;

/// Changer de nom quand les champs de `Recipe` changent : l'app reconstruit alors depuis le cache.
const CATALOG: &str = "catalog-v10.json";
const DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Serialize, Deserialize)]
pub struct Ingredient {
    pub name: String,
    pub qty_per_cover: f64,
    pub unit: String,
    pub optional: bool,
    /// Vignette Jow de l'ingrédient (peut être vide).
    #[serde(default)]
    pub image_url: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Recipe {
    pub id: String,
    /// « jow », ou `web::SOURCE` pour une recette importée d'un site.
    #[serde(default)]
    pub source: String,
    pub title: String,
    pub url: String,
    pub family: String,
    pub is_main_course: bool,
    pub archived: bool,
    pub kcal: f64,
    pub protein: f64,
    pub nutriscore: String,
    pub total_time: u32,
    pub price_cents: u32,
    /// Note Jow entre 0 et 1 (affichée sur 5).
    pub rating: f64,
    /// Nombre d'avis ; 0 : recette pas encore notée.
    pub rating_count: u32,
    pub min_covers: u32,
    pub habits: HashMap<String, bool>,
    pub seasonality: HashMap<String, bool>,
    pub composition: String,
    pub ingredients: Vec<Ingredient>,
    pub tools: Vec<String>,
    /// Équipements « non triviaux », comparés à ceux du profil comme dans l'app Jow.
    pub non_trivial_tool_ids: Vec<String>,
    /// Goûts Jow des ingrédients obligatoires (Poisson, Saumon…), pour les exclusions du profil.
    pub taste_ids: Vec<String>,
    /// Clés de `generator::TAGS` que la recette remplit.
    #[serde(default)]
    pub tags: Vec<String>,
    pub image_url: String,
}

impl Recipe {
    /// Note sur 5, arrondie au dixième comme dans l'app Jow.
    pub fn stars(&self) -> f64 {
        (self.rating * 50.0).round() / 10.0
    }
}

/// URL complète d'une image Jow (« ingredients/x.png.webp » ou déjà absolue).
fn static_url(path: &str) -> String {
    match path {
        "" => String::new(),
        p if p.starts_with("http") => p.to_string(),
        p => format!("https://static.jow.fr/{p}"),
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn flags(v: &Value) -> HashMap<String, bool> {
    v.as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, x)| Some((k.clone(), x.as_bool()?)))
                .collect()
        })
        .unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

/// Clés de `generator::TAGS` remplies par la recette, déduites des tags et scores Jow
/// (ou, pour une recette importée, de son champ `envies`).
fn tags(d: &Value) -> Vec<String> {
    let jow: Vec<&str> = d["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str())
        .collect();
    let computed = strings(&d["computedTags"]);
    let scores = &d["nutritionalrating"]["etiquettable"];
    let grade_in = |v: &Value, ok: &[&str]| {
        v.as_str()
            .is_some_and(|s| ok.contains(&s.to_lowercase().as_str()))
    };
    [
        ("balanced", grade_in(&scores["note_nutriscore"], &["a", "b"])),
        ("protein", jow.contains(&"Protéines")),
        ("veggies", num(&d["vegetablesWeightPerCover"]) >= 200.0),
        ("easy", d["difficulty"].as_i64() == Some(0)),
        ("onepan", jow.contains(&"One-pan")),
        ("comfort", computed.iter().any(|t| t == "comfort")),
        ("kids", jow.contains(&"Kids")),
        ("lowcarbon", grade_in(&scores["eco_score_new"], &["a+", "a"])),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .map(|(k, _)| k.to_string())
    // Recettes importées : envies déduites à l'import (modèle local, protéines).
    .chain(strings(&d["envies"]))
    .collect()
}

/// Extrait d'une recette complète les champs utiles au générateur.
pub fn trim(d: &Value) -> Option<Recipe> {
    if d.get("missing").is_some() {
        return None;
    }
    let id = d["id"].as_str()?.to_string();
    // Recette importée que Jow refuserait de créer (moins de 2 de ses ingrédients) : écartée.
    let jow_ingredients = d["constituents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["ingredient"]["id"].is_string() && c["userText"].is_null())
        .count();
    if d["source"] == "web" && jow_ingredients < 2 {
        return None;
    }
    let n = &d["nutritionFactsRaw"];
    let slug = text(&d["slug"]);
    let picture = d["editorialPictureUrl"]
        .as_str()
        .or(d["imageUrl"].as_str())
        .unwrap_or_default();
    Some(Recipe {
        source: text(&d["source"]),
        url: if let Some(url) = d["url"].as_str() {
            url.to_string()
        } else if slug.is_empty() {
            format!("https://jow.fr/recipes/{id}")
        } else {
            format!("https://jow.fr/recipes/{slug}-{id}")
        },
        title: text(&d["title"]),
        family: text(&d["family"]["name"]),
        is_main_course: d["isMainCourse"].as_bool() == Some(true),
        archived: d["isArchived"].as_bool().unwrap_or(false),
        kcal: num(&n["ENERC"]),
        protein: num(&n["PRO"]),
        nutriscore: text(&d["nutritionalrating"]["etiquettable"]["note_nutriscore"]).to_uppercase(),
        total_time: num(&d["totalPreparationAndCookingTime"]).round() as u32,
        price_cents: num(&d["pricePerPortion"]).round() as u32,
        rating: d["aggregateRating"].as_f64().unwrap_or(0.5),
        rating_count: num(&d["totalFeedbacks"]) as u32,
        min_covers: (num(&d["minimumCoversRequired"]) as u32).max(1),
        habits: flags(&d["eatingHabitsCompatibility"]),
        seasonality: flags(&d["seasonality"]),
        composition: text(&d["composition"]),
        ingredients: d["constituents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let name = c["ingredient"]["name"].as_str()?.to_string();
                Some(Ingredient {
                    name,
                    qty_per_cover: num(&c["quantityPerCover"]),
                    unit: text(&c["unit"]["name"]),
                    optional: c["isOptional"].as_bool().unwrap_or(false),
                    image_url: static_url(c["ingredient"]["imageUrl"].as_str().unwrap_or_default()),
                })
            })
            .collect(),
        tools: d["requiredTools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(String::from))
            .collect(),
        non_trivial_tool_ids: strings(&d["notTrivialRequiredToolsIds"]),
        taste_ids: {
            let mut ids: Vec<String> = d["constituents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["isOptional"].as_bool() != Some(true))
                .flat_map(|c| c["ingredient"]["tastes"].as_array().into_iter().flatten())
                .filter_map(|t| t["id"].as_str().map(String::from))
                .collect();
            ids.sort();
            ids.dedup();
            ids
        },
        tags: tags(d),
        image_url: static_url(picture),
        id,
    })
}

/// Contenu affiché dans la fiche recette, lu à la demande dans la recette complète en cache.
pub struct Details {
    /// Recette importée renommée : son titre sur le site d'origine.
    pub original_title: Option<String>,
    pub description: String,
    pub tip: String,
    pub steps: Vec<String>,
    /// Ingrédients « du placard » (huile, sel…), hors liste de courses.
    pub basics: Vec<Ingredient>,
    /// (libellé, quantité, unité) par portion.
    pub nutrition: Vec<(String, f64, String)>,
    pub prep_time: u32,
    pub cook_time: u32,
}

pub fn details(id: &str) -> Option<Details> {
    let d = read_doc(id)?;
    let ingredients = |key: &str| -> Vec<Ingredient> {
        d[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some(Ingredient {
                    name: c["ingredient"]["name"].as_str()?.to_string(),
                    qty_per_cover: num(&c["quantityPerCover"]),
                    unit: text(&c["unit"]["name"]),
                    optional: c["isOptional"].as_bool().unwrap_or(false),
                    image_url: static_url(c["ingredient"]["imageUrl"].as_str().unwrap_or_default()),
                })
            })
            .collect()
    };
    Some(Details {
        original_title: d["originalTitle"]
            .as_str()
            .filter(|t| *t != d["title"].as_str().unwrap_or_default())
            .map(String::from),
        description: text(&d["description"]),
        tip: text(&d["tip"]["description"]),
        steps: d["directions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["label"].as_str().map(String::from))
            .collect(),
        basics: ingredients("additionalConstituents"),
        nutrition: d["nutritionalFacts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| {
                Some((
                    n["label"].as_str()?.to_string(),
                    num(&n["amount"]),
                    text(&n["unit"]),
                ))
            })
            .collect(),
        prep_time: num(&d["preparationTime"]).round() as u32,
        cook_time: num(&d["cookingTime"]).round() as u32,
    })
}

pub fn load() -> Vec<Recipe> {
    store::read_json(CATALOG).unwrap_or_default()
}

fn full_dir() -> PathBuf {
    store::path("full")
}

/// Recettes importées des sites, au même format que les recettes Jow.
fn web_dir() -> PathBuf {
    store::path("web/recipes")
}

/// Recette complète (Jow ou importée) telle qu'enregistrée.
pub fn read_doc(id: &str) -> Option<Value> {
    let dir = if id.starts_with("web-") { web_dir() } else { full_dir() };
    read_gz(&dir.join(format!("{id}.json.gz")))
}

/// Enregistre une recette importée et la renvoie telle qu'elle entre au catalogue.
pub fn add_web(doc: &Value) -> Result<Recipe, String> {
    let recipe = trim(doc).ok_or("recette importée illisible")?;
    fs::create_dir_all(web_dir()).map_err(|e| e.to_string())?;
    write_gz(&web_dir().join(format!("{}.json.gz", recipe.id)), doc)?;
    Ok(recipe)
}

pub fn save(recipes: &[Recipe]) -> Result<(), String> {
    store::write_json(CATALOG, recipes)
}

pub fn has_cache() -> bool {
    fs::read_dir(full_dir())
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

fn read_gz(p: &Path) -> Option<Value> {
    serde_json::from_reader(GzDecoder::new(BufReader::new(File::open(p).ok()?))).ok()
}

fn write_gz(p: &Path, v: &Value) -> Result<(), String> {
    let tmp = p.with_extension("tmp");
    let mut enc = GzEncoder::new(
        BufWriter::new(File::create(&tmp).map_err(|e| e.to_string())?),
        Compression::default(),
    );
    serde_json::to_writer(&mut enc, v).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// Reconstruit le catalogue depuis les recettes complètes en cache (en parallèle, sans réseau).
pub fn build() -> Result<Vec<Recipe>, String> {
    let files: Vec<PathBuf> = fs::read_dir(full_dir())
        .map_err(|e| e.to_string())?
        .chain(fs::read_dir(web_dir()).into_iter().flatten())
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.to_string_lossy().ends_with(".json.gz"))
        .collect();
    let workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let chunk = files.len().div_ceil(workers).max(1);
    let mut recipes: Vec<Recipe> = thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|c| {
                s.spawn(move || {
                    c.iter()
                        .filter_map(|p| trim(&read_gz(p)?))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    recipes.sort_by(|a, b| a.title.cmp(&b.title));
    store::write_json(CATALOG, &recipes)?;
    Ok(recipes)
}

pub enum Progress {
    Message(String),
    Step(usize, usize),
    Done(Result<Vec<Recipe>, String>),
}

/// Recette complète, en réessayant sur les erreurs passagères. `None` si elle n'existe plus.
fn fetch_recipe(client: &Client, id: &str) -> Result<Option<Value>, String> {
    let mut last = String::new();
    for attempt in 0..4 {
        match client.call(Method::GET, &format!("/recipe/{id}"), None, None) {
            Ok(v) => return Ok(Some(v)),
            Err(ApiError { status: 404, .. }) => return Ok(None),
            Err(
                e @ ApiError {
                    status: 0 | 429 | 500..=599,
                    ..
                },
            ) => last = e.to_string(),
            Err(e) => return Err(e.to_string()),
        }
        thread::sleep(Duration::from_secs(5 << attempt));
    }
    Err(format!("échec répété sur la recette {id} ({last})"))
}

/// Télécharge les recettes manquantes (si `download`), puis reconstruit le catalogue.
pub fn refresh(tx: Sender<Progress>, download: bool) {
    let result = (|| -> Result<Vec<Recipe>, String> {
        if download {
            let client = Client::new();
            let _ = tx.send(Progress::Message("Liste des recettes…".into()));
            let list = client.call(
                Method::GET,
                "/recipes/visible?availabilityZoneId=FR",
                None,
                None,
            )?;
            let mut ids: Vec<String> = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["_id"].as_str().map(String::from))
                .collect();
            let mut seen = std::collections::HashSet::new();
            ids.retain(|id| seen.insert(id.clone()));
            fs::create_dir_all(full_dir()).map_err(|e| e.to_string())?;
            let todo: Vec<&String> = ids
                .iter()
                .filter(|id| !full_dir().join(format!("{id}.json.gz")).exists())
                .collect();
            for (i, id) in todo.iter().enumerate() {
                let _ = tx.send(Progress::Step(i, todo.len()));
                let recipe = fetch_recipe(&client, id)?
                    .unwrap_or_else(|| json!({"id": id, "missing": true}));
                write_gz(&full_dir().join(format!("{id}.json.gz")), &recipe)?;
                thread::sleep(DELAY);
            }
        }
        let _ = tx.send(Progress::Message("Construction du catalogue…".into()));
        build()
    })();
    let _ = tx.send(Progress::Done(result));
}

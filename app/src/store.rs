//! Fichiers de l'app, dans ~/Library/Application Support/Jow Menus.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::catalog::Recipe;
use crate::generator::Item;

pub fn data_dir() -> PathBuf {
    let dir = dirs::data_dir()
        .expect("dossier Application Support introuvable")
        .join("Jow Menus");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn path(name: &str) -> PathBuf {
    data_dir().join(name)
}

pub fn read_json<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(path(name)).ok()?).ok()
}

/// Écriture atomique : un fichier n'est jamais laissé à moitié écrit.
pub fn write_json<T: Serialize + ?Sized>(name: &str, value: &T) -> Result<(), String> {
    let target = path(name);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("tmp");
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, text)
        .and_then(|_| fs::rename(&tmp, &target))
        .map_err(|e| format!("{}: {e}", target.display()))
}

const TOKEN: &str = "jow_token";

pub fn has_token() -> bool {
    path(TOKEN).exists()
}

pub fn read_token() -> Option<String> {
    fs::read_to_string(path(TOKEN))
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

pub fn save_token(token: &str) -> Result<(), String> {
    let p = path(TOKEN);
    fs::write(&p, token).map_err(|e| e.to_string())?;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize)]
pub struct HistoryEntry {
    pub date: String,
    #[serde(rename = "recipeIds")]
    pub recipe_ids: Vec<String>,
}

const HISTORY: &str = "menus/history.json";

/// Recettes des `weeks` derniers menus envoyés, à ne pas reproposer.
pub fn recent_ids(weeks: usize) -> HashSet<String> {
    let history: Vec<HistoryEntry> = read_json(HISTORY).unwrap_or_default();
    history
        .iter()
        .rev()
        .take(weeks)
        .flat_map(|h| h.recipe_ids.iter().cloned())
        .collect()
}

#[derive(Serialize)]
struct SavedMenu<'a> {
    date: String,
    people: u32,
    recipes: Vec<&'a Recipe>,
    #[serde(rename = "shoppingList")]
    shopping_list: &'a [Item],
}

/// Enregistre le menu envoyé (menus/<date>.json) et l'ajoute à l'historique.
pub fn record_menu(people: u32, recipes: Vec<&Recipe>, items: &[Item]) -> Result<(), String> {
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let ids = recipes.iter().map(|r| r.id.clone()).collect();
    write_json(
        &format!("menus/{date}.json"),
        &SavedMenu {
            date: date.clone(),
            people,
            recipes,
            shopping_list: items,
        },
    )?;
    let mut history: Vec<HistoryEntry> = read_json(HISTORY).unwrap_or_default();
    history.push(HistoryEntry {
        date,
        recipe_ids: ids,
    });
    write_json(HISTORY, &history)
}

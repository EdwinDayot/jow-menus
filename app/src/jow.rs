//! Client de l'API Jow (non officielle) : catalogue, connexion, équipements, partage de menu.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::store;

const API: &str = "https://api.jow.fr/public";

#[derive(Debug)]
pub struct ApiError {
    /// 0 : erreur réseau (pas de réponse).
    pub status: u16,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.status == 0 {
            write!(f, "réseau : {}", self.message)
        } else {
            write!(f, "HTTP {} : {}", self.status, self.message)
        }
    }
}

impl From<ApiError> for String {
    fn from(e: ApiError) -> String {
        e.to_string()
    }
}

/// Élément nommé du profil Jow (équipement, ingrédient exclu).
#[derive(Clone, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// Objectifs du profil Jow (clés de `goals`).
pub const GOALS: [(&str, &str); 6] = [
    ("moreBalancedDiet", "Manger plus équilibré"),
    ("eatLessMeat", "Manger moins de viande"),
    ("payLess", "Payer moins cher"),
    ("cookDiscoverNewRecipes", "Découvrir de nouvelles recettes"),
    ("lightenMentalLoad", "Alléger la charge mentale"),
    ("avoidUnnecessaryPurchases", "Éviter les achats inutiles"),
];

/// Ce que l'app reprend du profil Jow (jow_profile.json).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub tools: Vec<Named>,
    /// Régimes actifs, clés de `eatingHabits` (vegetarian, porkless…).
    pub diets: Vec<String>,
    /// Goûts exclus (Poisson, Pignons de pin…), comparés aux goûts des ingrédients.
    pub excluded_tastes: Vec<Named>,
    /// Objectifs actifs, clés de `GOALS`.
    pub goals: Vec<String>,
}

pub struct Client {
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn new() -> Self {
        let http = reqwest::blocking::Client::builder()
            .user_agent("Mozilla/5.0 (personal menu planner)")
            .timeout(Duration::from_secs(60))
            .build()
            .expect("client HTTP");
        Self { http }
    }

    pub fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Result<Value, ApiError> {
        let mut req = self
            .http
            .request(method, format!("{API}{path}"))
            .header("Accept", "application/json")
            .header("Accept-Language", "fr");
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().map_err(|e| ApiError {
            status: 0,
            message: e.to_string(),
        })?;
        let status = resp.status().as_u16();
        let text = resp.text().map_err(|e| ApiError {
            status: 0,
            message: e.to_string(),
        })?;
        if !(200..300).contains(&status) {
            return Err(ApiError {
                status,
                message: text.chars().take(300).collect(),
            });
        }
        // Certaines créations répondent par du texte brut (201) : il est rendu tel quel.
        let value: Value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        // Certaines réponses sont enveloppées dans {"meta", "data"}.
        Ok(match value {
            Value::Object(mut m)
                if m.len() == 2 && m.contains_key("meta") && m.contains_key("data") =>
            {
                m.remove("data").unwrap_or_default()
            }
            v => v,
        })
    }

    /// Échange le refresh token contre un jeton d'accès ; garde le refresh token renouvelé.
    pub fn login(&self, refresh: &str) -> Result<String, String> {
        let auth = self.call(
            Method::POST,
            "/auth?createIfNotExist=true",
            None,
            Some(json!({"refreshToken": refresh, "availabilityZoneId": "FR"})),
        )?;
        // Un jeton invalide pourrait donner une session anonyme : on la refuse.
        let access = auth["accessToken"]
            .as_str()
            .filter(|_| auth["anonymous"].as_bool() != Some(true));
        let access = access
            .ok_or("Jeton refusé par Jow : recopie le refreshToken depuis jow.fr.")?
            .to_string();
        store::save_token(auth["refreshToken"].as_str().unwrap_or(refresh))?;
        Ok(access)
    }

    pub fn access_token(&self) -> Result<String, String> {
        let refresh = store::read_token().ok_or("Pas encore connecté à Jow.")?;
        self.login(&refresh)
    }

    /// Reprend du profil Jow les équipements, le régime et les ingrédients exclus (jow_profile.json).
    pub fn sync_profile(&self) -> Result<Profile, String> {
        let token = self.access_token()?;
        let profile = self.call(Method::GET, "/profile", Some(&token), None)?;
        let mut owned: HashSet<String> = profile["ownedRecipeTools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let catalog = self.call(Method::GET, "/recipetools", None, None)?;
        let mut names = HashMap::new();
        for tool in catalog.as_array().into_iter().flatten() {
            let (Some(id), Some(name)) = (tool["id"].as_str(), tool["name"].as_str()) else {
                continue;
            };
            names.insert(id.to_string(), name.to_string());
            let children: Vec<&Value> = tool["childrenTools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c.is_object())
                .collect();
            for c in &children {
                if let (Some(cid), Some(cname)) = (c["id"].as_str(), c["name"].as_str()) {
                    names.insert(cid.to_string(), format!("{name} ({cname})"));
                }
            }
            // Posséder un équipement « parent » couvre ses variantes, comme dans l'app.
            if owned.contains(id) {
                owned.extend(
                    children
                        .iter()
                        .filter_map(|c| c["id"].as_str().map(String::from)),
                );
            }
        }
        let mut tools: Vec<Named> = owned
            .into_iter()
            .map(|id| Named {
                name: names.get(&id).cloned().unwrap_or_else(|| "?".into()),
                id,
            })
            .collect();
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        let diets = profile["eatingHabits"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, on)| on.as_bool() == Some(true))
            .map(|(k, _)| k.clone())
            .collect();
        let excluded_tastes = profile["excludedIngredientTastes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some(Named {
                    id: t["id"].as_str()?.to_string(),
                    name: t["name"].as_str().unwrap_or("?").to_string(),
                })
            })
            .collect();
        let profile = Profile {
            tools,
            diets,
            excluded_tastes,
            goals: profile["goals"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, on)| on.as_bool() == Some(true))
                .map(|(k, _)| k.clone())
                .collect(),
        };
        store::write_json("jow_profile.json", &profile)?;
        Ok(profile)
    }

    /// Identifiants des recettes perso du compte Jow.
    pub fn uploaded_recipe_ids(&self, token: &str) -> Result<HashSet<String>, String> {
        let mut ids = HashSet::new();
        loop {
            let page = self.call(
                Method::GET,
                &format!("/recipes/uploaded?start={}&limit=100", ids.len()),
                Some(token),
                None,
            )?;
            let batch: Vec<String> = page["recipes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["id"].as_str().map(String::from))
                .collect();
            let before = ids.len();
            ids.extend(batch);
            if ids.len() == before || ids.len() as u64 >= page["total"].as_u64().unwrap_or(0) {
                return Ok(ids);
            }
        }
    }

    /// Envoie la photo d'une recette perso (JPEG) et renvoie le chemin à mettre dans `imageUrl`.
    pub fn upload_recipe_image(&self, token: &str, jpeg: Vec<u8>) -> Result<String, String> {
        let part = reqwest::blocking::multipart::Part::bytes(jpeg)
            .file_name("recette.jpg")
            .mime_str("image/jpeg")
            .map_err(|e| e.to_string())?;
        let resp = self
            .http
            .post(format!("{API}/recipes/uploaded/image"))
            .bearer_auth(token)
            .header("Accept", "application/json")
            .multipart(reqwest::blocking::multipart::Form::new().part("image", part))
            .send()
            .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let body: Value = resp.json().map_err(|e| format!("photo : HTTP {status}, {e}"))?;
        let body = if body.get("data").is_some() { body["data"].clone() } else { body };
        body["imageUrl"]
            .as_str()
            .filter(|_| (200..300).contains(&status))
            .map(String::from)
            .ok_or_else(|| format!("photo refusée par Jow (HTTP {status})"))
    }

    /// Crée une recette perso privée et renvoie son identifiant Jow.
    pub fn upload_recipe(&self, token: &str, body: &Value) -> Result<String, String> {
        let before = self.uploaded_recipe_ids(token)?;
        let created = self.call(Method::POST, "/recipes/uploaded", Some(token), Some(body.clone()))?;
        if let Some(id) = created["id"].as_str() {
            return Ok(id.to_string());
        }
        // Jow répond sans corps JSON : la nouvelle recette est celle qui vient d'apparaître.
        let after = self.uploaded_recipe_ids(token)?;
        after
            .difference(&before)
            .next()
            .cloned()
            .ok_or_else(|| "Jow n'a pas créé la recette importée.".into())
    }

    /// Crée le menu dans le compte Jow et renvoie le lien qui l'ouvre dans l'app.
    /// `meals` : (identifiant, couverts, source « jow » ou « user-generated »).
    pub fn share_menu(&self, token: &str, meals: &[(String, u32, &str)]) -> Result<String, String> {
        let token = token.to_string();
        let meals: Vec<Value> = meals
            .iter()
            .map(|(id, covers, source)| json!({"recipe": id, "source": source, "coversCount": covers}))
            .collect();
        let created = self.call(
            Method::POST,
            "/menu",
            Some(&token),
            Some(json!({ "meals": meals })),
        )?;
        let id = created["id"]
            .as_str()
            .ok_or("Réponse inattendue de Jow à la création du menu.")?;
        let link = self.call(
            Method::GET,
            &format!("/share/link?type=user-selection&id={id}"),
            Some(&token),
            None,
        )?;
        link["universalLink"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "Jow n'a pas renvoyé de lien de partage.".into())
    }
}

#[cfg(test)]
mod tests {
    /// Synchronise le vrai profil (réseau) : `cargo test sync_profile_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sync_profile_live() {
        let profile = super::Client::new()
            .sync_profile()
            .expect("synchronisation");
        let names = |v: &[super::Named]| {
            v.iter()
                .map(|n| n.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("régime : {:?}", profile.diets);
        println!("objectifs : {:?}", profile.goals);
        println!("exclus : {}", names(&profile.excluded_tastes));
        println!("équipements : {}", names(&profile.tools));
    }
}

#[cfg(test)]
mod uploaded_real {
    /// Recettes perso du compte Jow (lecture seule) : `cargo test uploaded_list_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn uploaded_list_real() {
        let c = super::Client::new();
        let t = c.access_token().unwrap();
        let page = c.call(reqwest::Method::GET, "/recipes/uploaded?start=0&limit=100", Some(&t), None).unwrap();
        println!("total {}", page["total"]);
        for r in page["recipes"].as_array().unwrap() {
            println!("{}  {}  {}", r["id"], r["createdAt"], r["title"]);
        }
    }
}

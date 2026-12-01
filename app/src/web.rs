//! Recettes du web : recherche sur Marmiton, lecture du format schema.org « Recipe » publié par
//! les sites, et traduction en recette au format Jow (ingrédients Jow, unités Jow). Le catalogue,
//! les filtres et la liste de courses les traitent ensuite comme les recettes Jow.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::Recipe;
use crate::jow::Client;
use crate::store;

/// `source` des recettes importées (les recettes Jow ont « jow »).
pub const SOURCE: &str = "web";
/// Pause entre deux pages d'un site : on reste un visiteur discret.
const DELAY: Duration = Duration::from_millis(1200);
/// Correspondances nom → ingrédient Jow (v3 : choisies par le modèle local parmi les résultats Jow).
const INGREDIENTS: &str = "web/ingredients-v3.json";
const UPLOADED: &str = "web/uploaded.json";
const QUANTITIES: &str = "web/quantities.json";
const SEARCH_LOG: &str = "web/searched.json";
const SETTINGS: &str = "web/settings.json";
/// Mots-clés lus par recherche : les moins explorés d'abord, pour varier d'une recherche à l'autre.
const QUERIES_PER_RUN: usize = 12;
/// Lignes sans équivalent Jow qui ne changent rien au régime.
const NEUTRAL: [&str; 4] = ["eau", "sel", "poivre", "glaçon"];
pub const DIETS: [&str; 6] = [
    "vegetarian",
    "vegan",
    "porkless",
    "pescatarian",
    "glutenFree",
    "dairyFree",
];

/// Unités Jow (identifiants de /ingredients/units) et mots qui les désignent dans les recettes,
/// avec le facteur vers l'unité Jow (« 200 g » = 0,2 Kilogramme).
const UNITS: [(&str, &str, &[&str], f64); 17] = [
    ("Kilogramme", "598c239e14246c127285c14a", &["kg", "kilo", "kilos", "kilogramme", "kilogrammes"], 1.0),
    ("Kilogramme", "598c239e14246c127285c14a", &["g", "gr", "gramme", "grammes"], 0.001),
    ("Litre", "598c237f14246c127285c149", &["l", "litre", "litres"], 1.0),
    ("Litre", "598c237f14246c127285c149", &["dl"], 0.1),
    ("Litre", "598c237f14246c127285c149", &["cl"], 0.01),
    ("Litre", "598c237f14246c127285c149", &["ml"], 0.001),
    ("Cuillère à soupe", "599215dde9f1de001116bbb6", &["cuillère à soupe", "cuillères à soupe", "cuillerée à soupe", "cuillerées à soupe", "c. à soupe", "c.à soupe", "c à soupe", "càs", "cas", "cs", "c.s."], 1.0),
    ("Cuillère à café", "599215cce9f1de001116bbb5", &["cuillère à café", "cuillères à café", "cuillerée à café", "cuillerées à café", "c. à café", "c.à café", "c à café", "càc", "cac", "cc", "c.c.", "cuillère à thé", "cuillères à thé", "c. à thé", "c.à thé", "c à thé", "cuillère de thé", "cuillères de thé"], 1.0),
    ("Pincée", "59aee0b9ce73010011243bc5", &["pincée", "pincées"], 1.0),
    ("Gousse", "59ad288c7a6c8e0011347126", &["gousse", "gousses"], 1.0),
    ("Tranche", "598c240914246c127285c14c", &["tranche", "tranches"], 1.0),
    ("Sachet", "5a79ef446b179e0014abd602", &["sachet", "sachets"], 1.0),
    ("Verre", "598c980ffd48320011c1af0b", &["verre", "verres"], 1.0),
    ("Bouquet", "59aafb6b797a8c00111778a6", &["bouquet", "bouquets", "botte", "bottes"], 1.0),
    ("Brin", "623b21bae8fcfd16ad7b26ec", &["brin", "brins"], 1.0),
    ("Pièce", "598c23d414246c127285c14b", &["pièce", "pièces"], 1.0),
    ("Cuillère à soupe", "599215dde9f1de001116bbb6", &["cuillère", "cuillères", "cuillerée", "cuillerées"], 1.0),
];
const PIECE: (&str, &str) = ("Pièce", "598c23d414246c127285c14b");
/// Contenants : « 1 boîte de 400 g de pois chiches » se lit « 400 g de pois chiches ».
/// Seulement suivis de « de » : « carrés de sucre », mais « carré frais » est un fromage.
const CONTAINERS: [&str; 32] = [
    "boîtes", "boîte", "boites", "boite", "conserves", "conserve", "blocs", "bloc", "poignées",
    "poignée", "pointes", "pointe", "morceaux", "morceau", "feuilles", "feuille", "pots", "pot",
    "briques", "brique", "paquets", "paquet", "carrés", "carré", "boules", "boule", "dosettes",
    "dosette", "tablettes", "tablette", "cubes", "cube",
];
/// Contenants qui sont des emballages : un poids entre parenthèses y est par emballage.
const PACKAGES: [&str; 14] = [
    "boîtes", "boîte", "boites", "boite", "conserves", "conserve", "briques", "brique", "paquets",
    "paquet", "pots", "pot", "dosettes", "dosette",
];
/// Mots de préparation ou de taille, inutiles pour trouver l'ingrédient.
/// (« haché » reste : « bœuf haché » n'est pas « bœuf » ; « petit » aussi : « petit salé ».)
const NOISE: [&str; 18] = [
    "émincés", "émincées", "émincé", "émincée", "râpé", "râpée", "râpés", "égouttés",
    "égouttées", "finement", "gros", "grosse", "moyen", "moyenne", "dégraissé", "dégraissée",
    "fraîchement", "dissout",
];
/// Famille Jow « Plat » des recettes perso.
const MAIN_FAMILY: &str = "5fc78542aaaddb03d10f47bc";

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent("Mozilla/5.0 (personal menu planner)")
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client HTTP")
}

fn get_text(http: &reqwest::blocking::Client, url: &str) -> Result<String, String> {
    let resp = http.get(url).send().map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{url} : HTTP {}", resp.status().as_u16()));
    }
    resp.text().map_err(|e| e.to_string())
}

// ---------- Lecture des pages ----------

/// Liens des recettes de la page de résultats Marmiton (cartes de résultat, pas la barre latérale).
fn marmiton_results(html: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for (i, _) in html.match_indices("class=\"card-content") {
        let Some(href) = html[i..].find("href=\"").map(|h| i + h + 6) else {
            continue;
        };
        let Some(end) = html[href..].find('"') else {
            continue;
        };
        let link = &html[href..href + end];
        if link.contains("/recettes/recette_") {
            let url = if link.starts_with("http") {
                link.to_string()
            } else {
                format!("https://www.marmiton.org{link}")
            };
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
    }
    urls
}

/// Objet schema.org « Recipe » publié dans la page (JSON-LD).
pub fn schema_recipe(html: &str) -> Option<Value> {
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Array(items) => items.iter().find_map(find),
            Value::Object(o) => {
                let is_recipe = match &o.get("@type") {
                    Some(Value::String(t)) => t == "Recipe",
                    Some(Value::Array(t)) => t.iter().any(|t| t == "Recipe"),
                    _ => false,
                };
                if is_recipe {
                    Some(v)
                } else {
                    o.get("@graph").and_then(find)
                }
            }
            _ => None,
        }
    }
    let mut rest = html;
    while let Some(start) = rest.find("application/ld+json") {
        rest = &rest[start..];
        let body = &rest[rest.find('>')? + 1..];
        let end = body.find("</script>")?;
        if let Ok(v) = serde_json::from_str::<Value>(&body[..end])
            && let Some(r) = find(&v)
        {
            return Some(r.clone());
        }
        rest = &body[end..];
    }
    None
}

/// Premier nombre d'un texte (« 559 calories », « 6 personnes », « 4.8 »).
fn first_number(s: &str) -> Option<f64> {
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let num: String = s[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .collect();
    num.replace(',', ".").trim_end_matches('.').parse().ok()
}

fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => first_number(s),
        Value::Array(a) => a.iter().find_map(as_number),
        _ => None,
    }
}

/// Durée ISO 8601 (« PT1H20M ») en minutes.
fn minutes(v: &Value) -> u32 {
    let s = v.as_str().unwrap_or_default();
    let (mut total, mut n) = (0.0, String::new());
    for c in s.chars() {
        match c {
            '0'..='9' | '.' => n.push(c),
            'H' => total += n.parse::<f64>().unwrap_or(0.0) * 60.0,
            'M' => total += n.parse::<f64>().unwrap_or(0.0),
            'D' => total += n.parse::<f64>().unwrap_or(0.0) * 1440.0,
            _ => {}
        }
        if c.is_ascii_alphabetic() {
            n.clear();
        }
    }
    total.round() as u32
}

/// Titre sans les ajouts du site (« Chili con tofu : la meilleure recette »).
fn clean_title(title: &str) -> String {
    title.split(" : ").next().unwrap_or(title).trim().to_string()
}

/// Titre comparable : minuscules, sans accents ni ponctuation.
pub fn normalize(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        let base = match c {
            'à' | 'â' | 'ä' | 'á' => "a",
            'é' | 'è' | 'ê' | 'ë' => "e",
            'î' | 'ï' => "i",
            'ô' | 'ö' => "o",
            'ù' | 'û' | 'ü' => "u",
            'ç' => "c",
            'œ' => "oe",
            'æ' => "ae",
            c if c.is_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ => " ",
        };
        out.push_str(base);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn image(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.first().map(image).unwrap_or_default(),
        Value::Object(o) => o.get("url").map(image).unwrap_or_default(),
        _ => String::new(),
    }
}

fn steps(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().flat_map(steps).collect(),
        Value::Object(o) => match (o.get("itemListElement"), o.get("text")) {
            (Some(items), _) => steps(items),
            (None, Some(Value::String(t))) => vec![t.clone()],
            _ => vec![],
        },
        _ => vec![],
    }
    .into_iter()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
    .collect()
}

// ---------- Ingrédients ----------

/// Ligne d'ingrédient lue : « 2 cuillères à soupe d'huile d'olive ».
#[derive(Debug, PartialEq)]
pub struct Line {
    pub quantity: Option<f64>,
    /// (nom Jow de l'unité, facteur vers cette unité)
    pub unit: Option<(&'static str, f64)>,
    pub name: String,
}

fn leading_quantity(s: &str) -> (Option<f64>, &str) {
    let s = s.trim_start();
    for (word, q) in [("½", 0.5), ("¼", 0.25), ("¾", 0.75), ("une ", 1.0), ("un ", 1.0), ("demie ", 0.5), ("demi ", 0.5), ("demi-", 0.5)] {
        if let Some(rest) = s.strip_prefix(word) {
            return (Some(q), rest);
        }
    }
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '/' | ' ' | '½' | '-')))
        .unwrap_or(s.len());
    let token = s[..end].trim();
    // « 1/2 », « 1 1/2 », « 2-3 » (on prend le premier), « 1,5 », « 1½ »
    let mut total = 0.0;
    let mut found = false;
    for part in token.split(' ').filter(|p| !p.is_empty()) {
        let part = part.split('-').next().unwrap_or(part);
        let value = if let Some((a, b)) = part.split_once('/') {
            match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(a), Ok(b)) if b > 0.0 => Some(a / b),
                _ => None,
            }
        } else if let Some(n) = part.strip_suffix('½') {
            Some(n.parse::<f64>().unwrap_or(0.0) + 0.5)
        } else {
            part.replace(',', ".").parse::<f64>().ok()
        };
        match value {
            Some(v) => {
                total += v;
                found = true;
            }
            None => break,
        }
    }
    if found { (Some(total), &s[end..]) } else { (None, s) }
}

pub fn parse_line(raw: &str) -> Line {
    // Sans les précisions entre parenthèses ni après « ou » : « 300 g de haricots (ou en boîte) ».
    let (mut text, mut aside) = (String::new(), String::new());
    let mut depth = 0;
    for c in raw.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            c if depth == 0 => text.push(c),
            c => aside.push(c),
        }
    }
    let text = text.replace('’', "'").to_lowercase();
    let text = text.split(" ou ").next().unwrap_or(&text).trim().to_string();
    let (quantity, rest) = leading_quantity(&text);
    let mut rest = rest.trim_start();
    // « 1 bonne cuillère à soupe », « 1 grosse pincée » : l'adjectif cache l'unité.
    const SIZES: [&str; 14] = [
        "bonnes ", "bonne ", "bons ", "bon ", "grosses ", "grosse ", "gros ", "petites ",
        "petite ", "petits ", "petit ", "belles ", "belle ", "grande ",
    ];
    // Seulement devant une unité : « petits pois » et « petit salé » restent entiers.
    let starts_with_unit = |s: &str| {
        UNITS.iter().any(|(_, _, words, _)| words.iter().any(|w| s.starts_with(w)))
            || CONTAINERS.iter().any(|c| s.starts_with(c))
    };
    while let Some(after) = SIZES
        .iter()
        .find_map(|w| rest.strip_prefix(w))
        .filter(|a| starts_with_unit(a.trim_start()))
    {
        rest = after.trim_start();
    }
    let mut unit = None;
    let mut name = rest;
    let mut best = 0;
    for (jow, _, words, factor) in UNITS {
        for w in words {
            let matches = rest.strip_prefix(w).is_some_and(|after| {
                (after.is_empty() || after.starts_with([' ', '\'', '.']))
                    // « bouquet garni » est un ingrédient, pas un bouquet de « garni ».
                    && !after.starts_with(" garni")
            });
            if matches && w.len() > best {
                best = w.len();
                unit = Some((jow, factor));
                name = &rest[w.len()..];
            }
        }
    }
    // « 1 filet d'huile d'olive », « 1 trait de tabasco » : une cuillère à soupe, à café.
    if unit.is_none() {
        for (prefix, skip, as_unit) in [
            ("filet d'huile", "filet ", "Cuillère à soupe"),
            ("filets d'huile", "filets ", "Cuillère à soupe"),
            ("filet de sauce", "filet ", "Cuillère à soupe"),
            ("filet de vinaigre", "filet ", "Cuillère à soupe"),
            ("filet de jus", "filet ", "Cuillère à soupe"),
            ("trait de ", "trait ", "Cuillère à café"),
        ] {
            if name.starts_with(prefix) {
                unit = Some((as_unit, 1.0));
                name = &name[skip.len()..];
                break;
            }
        }
    }
    // « 1 cuillère à soupe rase de cumin »
    let trimmed = name.trim_start_matches(['.', ' ']);
    let name = ["rases ", "rase ", "bombées ", "bombée "]
        .iter()
        .find_map(|w| trimmed.strip_prefix(w))
        .unwrap_or(trimmed);
    let strip_de = |n: &'_ str| -> String {
        let n = n.trim_start_matches(['.', ' ']);
        ["de ", "d'", "des ", "du "]
            .iter()
            .find_map(|p| n.strip_prefix(p))
            .unwrap_or(n)
            .to_string()
    };
    let mut name = strip_de(name);
    let mut quantity = quantity;
    // Emballage (« 2 boîtes de tomates (400 g) ») : le poids est par boîte. Sinon (« 4 poignées
    // de choux (300 g) », « 2 courgettes (500 g) »), le poids entre parenthèses est le total.
    let mut packaged = false;
    if unit.is_none()
        && let Some((container, rest)) = CONTAINERS.iter().find_map(|c| {
            name.strip_prefix(c)
                .filter(|r| [" de ", " d'", " du ", " des "].iter().any(|d| r.starts_with(d)))
                .map(|r| (*c, r))
        })
    {
        packaged = PACKAGES.contains(&container);
        let inner = parse_line(&strip_de(rest));
        // « 1 cube de volaille » : un cube, c'est du bouillon.
        name = if ["cube", "cubes", "tablette", "tablettes"].contains(&container)
            && !inner.name.contains("bouillon")
            && !inner.name.contains("fond")
        {
            format!("bouillon de {}", inner.name)
        } else {
            inner.name
        };
        // « 1 boîte de 400 g de… » : la quantité du contenu compte, multipliée par le nombre.
        if inner.unit.is_some() {
            quantity = Some(quantity.unwrap_or(1.0) * inner.quantity.unwrap_or(1.0));
            unit = inner.unit;
        }
    }
    // « 1 noix de beurre » : c'est du beurre (mais « noix de cajou » reste des noix de cajou).
    for nut in ["noix de beurre", "noisette de beurre", "noisettes de beurre"] {
        if name.starts_with(nut) {
            name = "beurre".to_string();
        }
    }
    // « 1 boîte de tomates pelées (400 g) » : le poids entre parenthèses fait foi.
    if unit.is_none() && !aside.trim().is_empty() {
        let inside = parse_line(&aside);
        if inside.unit.is_some() && inside.name.is_empty() {
            quantity = Some(if packaged {
                quantity.unwrap_or(1.0) * inside.quantity.unwrap_or(1.0)
            } else {
                inside.quantity.unwrap_or(1.0)
            });
            unit = inside.unit;
        }
    }
    let name: Vec<&str> = name
        .split_whitespace()
        .filter(|w| !NOISE.contains(w))
        .collect();
    let name = name.join(" ");
    // La suite après « en », « dans » précise l'usage, pas l'ingrédient (« pour » non :
    // « pains pour hamburger », « riz pour risotto »).
    let name = [" en ", " dans "]
        .iter()
        .fold(name.as_str(), |n, cut| n.split(cut).next().unwrap_or(n));
    Line {
        quantity,
        unit,
        name: name.trim().trim_end_matches(['.', ',']).to_string(),
    }
}

/// Mots significatifs, sans accents ni pluriel simple.
fn words(s: &str) -> Vec<String> {
    normalize(s)
        .split(' ')
        .filter(|w| w.len() > 2)
        .map(|w| singular(w).to_string())
        .collect()
}

/// Noms que Jow connaît sous un autre nom (sa recherche ne fait pas le lien).
fn canonical(name: &str) -> String {
    const SYNONYMS: [(&str, &str); 12] = [
        ("blancs de poulet", "escalope de poulet"),
        ("blanc de poulet", "escalope de poulet"),
        ("jaunes d'oeuf", "oeuf"),
        ("lentilles vertes", "lentilles"),
        ("steaks de soja", "steak végétal"),
        ("steak de soja", "steak végétal"),
        ("steaks vegetariens", "steak végétal"),
        ("steak vegetarien", "steak végétal"),
        ("steaks vegetaux", "steak végétal"),
        ("hache de soja", "haché végétal"),
        ("pates a lasagne", "lasagnes"),
        ("feuilles de lasagne", "lasagnes"),
    ];
    // Noms génériques : la variante courante (et pour le bouillon, celle qui va à tous les régimes).
    const GENERIC_NAMES: [(&str, &str); 14] = [
        ("pomme de terre", "pommes de terre"),
        ("lardons allumette", "lardons"),
        ("bouillon culinaire", "bouillon de légumes"),
        ("mais", "maïs en conserve"),
        ("oignons verts", "cébette"),
        ("bouillon", "bouillon de légumes"),
        ("cube de bouillon", "bouillon de légumes"),
        ("cube de bouillon culinaire", "bouillon de légumes"),
        ("tablette de bouillon", "bouillon de légumes"),
        ("oignon", "oignon jaune"),
        ("saumon", "saumon frais"),
        ("jambon cuit", "jambon blanc"),
        ("tofu", "tofu nature"),
        ("lait de soja", "boisson soja"),
    ];
    // Comparés mot à mot, sans pluriel : « pâtes à lasagnes », « steaks de soja à la tomate ».
    let n = words(name);
    GENERIC_NAMES
        .iter()
        .find(|(from, _)| n == words(from))
        .or_else(|| SYNONYMS.iter().find(|(from, _)| n.starts_with(&words(from))))
        .map(|(_, to)| to.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// L'ingrédient Jow est bien celui de la recette, pas un produit qui le contient. Jow nomme
/// le produit d'abord, la forme entre parenthèses : son premier mot doit être dans la ligne
/// (« tomates fraîches » → Tomate), ou la ligne doit décrire la forme en deux mots au moins
/// (« steak haché » → Bœuf (steak haché frais)). « Crozets au sarrasin » n'est pas du sarrasin.
fn same_ingredient(query: &str, candidate: &str) -> bool {
    let (main, detail) = candidate.split_once('(').unwrap_or((candidate, ""));
    let (q, m, d) = (words(query), words(main), words(detail));
    // Catégories qui précèdent le produit chez Jow : « Sauce pesto », « Pâtes (coquillettes) ».
    const GENERIC: [&str; 8] = ["sauce", "feuille", "pate", "salade", "courge", "graine", "bouquet", "kit"];
    // Morceaux et contenants : le produit est le mot suivant (« filets de saumon »).
    const PARTS: [&str; 10] = ["filet", "blanc", "morceau", "tranche", "escalope", "cuisse", "dos", "pave", "brique", "boite"];
    let all: Vec<&String> = m.iter().chain(&d).collect();
    // Nom principal de la ligne : « steaks de soja à la tomate » parle de steaks, pas de tomate.
    let head = q.iter().find(|w| !GENERIC.contains(&w.as_str()) && !PARTS.contains(&w.as_str()));
    (m.first().is_some_and(|w| q.contains(w)) && head.is_none_or(|h| all.contains(&h)))
        // La forme seule ne suffit qu'avec au moins deux mots : « sésame » n'est pas du Tofu (sésame).
        || (q.len() >= 2 && q.iter().all(|w| d.contains(w)))
        || (m.first().is_some_and(|w| GENERIC.contains(&w.as_str()))
            && !q.is_empty()
            && q.iter().all(|w| all.contains(&w)))
}

/// Mot sans pluriel simple (« poireaux » → « poireau », « oignons » → « oignon »).
fn singular(w: &str) -> &str {
    w.strip_suffix('x').or(w.strip_suffix('s')).filter(|s| s.len() > 2).unwrap_or(w)
}

/// Ressemblance entre le nom cherché et un nom d'ingrédient Jow : le premier mot compte en plus,
/// les mots du nom principal plus que ceux entre parenthèses (« Tofu (sésame) » n'est pas du
/// sésame), les mots en trop pénalisent (« Soupe poireaux pomme de terre » pour « poireaux »).
fn closeness(query: &str, candidate: &str) -> f64 {
    let (main, detail) = candidate.split_once('(').unwrap_or((candidate, ""));
    let (q, m, d) = (words(query), words(main), words(detail));
    let shared_main = m.iter().filter(|w| q.contains(w)).count() as f64;
    let shared_detail = d.iter().filter(|w| q.contains(w)).count() as f64;
    let extra = (m.len() + d.len()) as f64 - shared_main - shared_detail;
    1.5 * shared_main + shared_detail - 0.2 * extra
}

/// Ingrédient Jow correspondant à un nom, avec ce qu'il faut pour le régime et l'envoi.
#[derive(Clone, Serialize, Deserialize)]
pub struct JowIngredient {
    pub id: String,
    pub name: String,
    pub image_url: String,
    pub taste_ids: Vec<String>,
    /// (nom, identifiant) des unités acceptées par Jow pour cet ingrédient.
    pub units: Vec<(String, String)>,
    pub habits: HashMap<String, bool>,
}

/// Ingrédient Jow pour un nom (déjà canonique) : parmi les 5 premiers résultats de la recherche
/// Jow qui sont bien cet ingrédient, le plus proche du nom (l'ordre de Jow comptant aussi : il
/// classe bien « Lasagnes » avant « Pâtes (spaghetti) »), avec son régime et ses unités.
///
/// Avec un modèle local, c'est lui qui choisit parmi les 8 premiers résultats (sauf correspondance
/// exacte, mêmes mots) : les règles de mots ne départagent pas « Oignon jaune » d'« Oignon
/// nouveau » ni « Steak haché » de « Steak végétal ». Sans modèle, le plus proche par les mots.
fn lookup(client: &Client, name: &str, model: Option<&str>) -> Result<Option<JowIngredient>, String> {
    // « oignon haché » : Jow n'a que l'oignon ; on le reprend sans la préparation. (« bœuf
    // haché », lui, existe tel quel et est trouvé au premier essai.)
    let found = lookup_as_written(client, name, model)?;
    let plain: Vec<&str> = name
        .split_whitespace()
        .filter(|w| {
            !matches!(
                normalize(w).as_str(),
                "hache" | "haches" | "hachee" | "hachees" | "ecrase" | "ecrasee" | "ecrasees"
                    | "ecrases" | "moulu" | "moulue" | "pele" | "pelee" | "pelees" | "epepinees"
            )
        })
        .collect();
    if found.is_none() && plain.len() < name.split_whitespace().count() && !plain.is_empty() {
        return lookup_as_written(client, &plain.join(" "), model);
    }
    Ok(found)
}

fn lookup_as_written(client: &Client, name: &str, model: Option<&str>) -> Result<Option<JowIngredient>, String> {
    // Jow trouve mieux au singulier en -x (« poireaux » → « poireau »).
    let query = name
        .split(' ')
        .map(|w| w.strip_suffix('x').filter(|s| s.len() > 3).unwrap_or(w))
        .collect::<Vec<_>>()
        .join(" ");
    let found = client.call(
        Method::GET,
        &format!(
            "/ingredients/search?query={}&limit=8&start=0&availabilityZoneId=FR",
            url_encode(&query)
        ),
        None,
        None,
    )?;
    let results: Vec<&Value> = found.as_array().into_iter().flatten().collect();
    let label = |v: &Value| v["name"].as_str().unwrap_or_default().to_string();
    let sorted_words = |s: &str| {
        let mut w = words(s);
        w.sort();
        w
    };
    let exact = results.iter().find(|v| sorted_words(&label(v)) == sorted_words(name));
    let best: Option<&Value> = match (exact, model) {
        (Some(v), _) => Some(v),
        (None, Some(model)) if !results.is_empty() => {
            let options: Vec<String> = results.iter().map(|v| label(v)).collect();
            crate::enrich::choose_ingredient(model, name, &options)?.map(|i| results[i])
        }
        _ => results
            .iter()
            .enumerate()
            .filter(|(_, v)| same_ingredient(name, &label(v)))
            .max_by(|(i, x), (j, y)| {
                let score = |v: &Value, k: usize| closeness(name, &label(v)) - k as f64 * 0.3;
                score(x, *i).total_cmp(&score(y, *j))
            })
            .map(|(_, v)| *v),
    };
    let Some(i) = best else {
        return Ok(None);
    };
    let id = i["id"].as_str().unwrap_or_default().to_string();
    let detail = client.call(
        Method::GET,
        &format!("/ingredient/{id}?availabilityZoneId=FR"),
        None,
        None,
    )?;
    let unit = |u: &Value| Some((u["name"].as_str()?.to_string(), u["id"].as_str()?.to_string()));
    let mut units: Vec<(String, String)> = unit(&i["naturalUnit"]).into_iter().collect();
    units.extend(
        i["alternativeUnits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| unit(&a["unit"])),
    );
    Ok(Some(JowIngredient {
        name: i["name"].as_str().unwrap_or(name).to_string(),
        image_url: i["imageUrl"].as_str().unwrap_or_default().to_string(),
        taste_ids: i["tastes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["id"].as_str().map(String::from))
            .collect(),
        units,
        habits: DIETS
            .iter()
            .map(|d| (d.to_string(), detail["eatingHabitsCompatibility"][d].as_bool() == Some(true)))
            .collect(),
        id,
    }))
}

/// Correspondances nom → ingrédient Jow, gardées entre deux recherches.
pub struct Matcher {
    client: Client,
    cache: HashMap<String, Option<JowIngredient>>,
    /// Modèle local qui traduit les quantités que Jow ne lit pas (« 1 bloc de tofu »).
    model: Option<String>,
    /// « modèle|ligne|ingrédient » → (quantité, unité Jow) pour toute la recette.
    quantities: HashMap<String, Option<(f64, String)>>,
}

impl Matcher {
    pub fn new(model: Option<String>) -> Self {
        Self {
            client: Client::new(),
            cache: store::read_json(INGREDIENTS).unwrap_or_default(),
            model,
            quantities: store::read_json(QUANTITIES).unwrap_or_default(),
        }
    }

    pub fn save(&self) {
        let _ = store::write_json(INGREDIENTS, &self.cache);
        let _ = store::write_json(QUANTITIES, &self.quantities);
    }

    /// Quantité de `line` dans une unité acceptée par `j`, demandée au modèle local.
    /// Sans modèle ou si Ollama ne répond pas : `None` (la ligne reste en texte).
    fn convert(&mut self, line: &str, j: &JowIngredient) -> Option<(f64, String)> {
        let model = self.model.as_ref()?;
        let key = format!("{model}|{}|{}", normalize(line), j.id);
        if let Some(hit) = self.quantities.get(&key) {
            return hit.clone();
        }
        let units: Vec<String> = j.units.iter().map(|(n, _)| n.clone()).collect();
        let answer = crate::llm::convert(model, line, &j.name, &units).ok()?;
        self.quantities.insert(key, answer.clone());
        answer
    }

    pub fn find(&mut self, name: &str) -> Result<Option<JowIngredient>, String> {
        let name = &canonical(name);
        let key = normalize(name);
        if key.is_empty() {
            return Ok(None);
        }
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit.clone());
        }
        let hit = lookup(&self.client, name, self.model.as_deref())?;
        self.cache.insert(key, hit.clone());
        thread::sleep(Duration::from_millis(150));
        Ok(hit)
    }

    /// Cherche d'avance chez Jow, sur plusieurs fils, les ingrédients pas encore en cache.
    pub fn prefetch(&mut self, names: &[String]) -> Result<(), String> {
        let model = self.model.as_deref();
        let mut todo: Vec<(String, String)> = Vec::new();
        for n in names {
            let name = canonical(n);
            let key = normalize(&name);
            if !key.is_empty() && !self.cache.contains_key(&key) && !todo.iter().any(|(k, _)| *k == key) {
                todo.push((key, name));
            }
        }
        let chunk = todo.len().div_ceil(4).max(1);
        let found: Vec<Result<Vec<(String, Option<JowIngredient>)>, String>> = thread::scope(|s| {
            let handles: Vec<_> = todo
                .chunks(chunk)
                .map(|part| {
                    s.spawn(move || {
                        let client = Client::new();
                        part.iter()
                            .map(|(key, name)| Ok((key.clone(), lookup(&client, name, model)?)))
                            .collect()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("fil interrompu".into()))).collect()
        });
        for part in found {
            self.cache.extend(part?);
        }
        Ok(())
    }
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ---------- Conversion en recette au format Jow ----------

/// Ce que le modèle avait dit d'une recette déjà importée (titre, envies, régime).
fn previous_rating(prev: &Value) -> crate::enrich::Rating {
    let diets_from = if prev["modelDiets"].is_object() {
        &prev["modelDiets"]
    } else {
        // Importée avant l'enregistrement de l'avis du modèle : son régime final en tient lieu.
        &prev["eatingHabitsCompatibility"]
    };
    crate::enrich::Rating {
        title: prev["title"].as_str().map(String::from),
        envies: prev["envies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str())
            .filter(|e| *e != "protein") // recalculé
            .map(String::from)
            .collect(),
        diets: DIETS
            .iter()
            .map(|d| (d.to_string(), diets_from[d].as_bool() == Some(true)))
            .collect(),
    }
}

/// Identifiant d'une recette importée : le numéro de la fiche (`…_172359.aspx` → `web-172359`).
fn web_id(url: &str) -> String {
    format!(
        "web-{}",
        url.trim_end_matches(".aspx").rsplit(['_', '/']).next().unwrap_or_default()
    )
}

/// (viande, porc, poisson ou fruits de mer) mentionnés dans une ligne d'ingrédient. Une mention
/// végétale (« steak végétal », « lardons de soja ») l'emporte ; « beurre pour le moule » n'est
/// pas une moule.
pub fn animal_kinds(line: &str) -> (bool, bool, bool) {
    const MEAT: [&str; 37] = [
        "boeuf", "veau", "agneau", "mouton", "poulet", "poule", "poulets", "dinde", "canard",
        "volaille", "lapin", "pintade", "caille", "coquelet", "gibier", "biche", "chevreuil",
        "sanglier", "magret", "gesier", "gesiers", "foie", "viande", "viandes", "gelatine",
        "merguez", "rosbif", "bavette", "entrecote", "paleron", "gigot", "escalope", "escalopes",
        "cuisse", "cuisses", "steak", "steaks",
    ];
    const PORK: [&str; 27] = [
        "porc", "jambon", "lard", "lardon", "lardons", "bacon", "pancetta", "coppa", "speck", "poitrine",
        "chorizo", "saucisse", "saucisses", "saucisson", "saucissons", "andouille", "boudin",
        "rillettes", "travers", "palette", "echine", "knack", "knacks", "prosciutto", "serrano",
        "mortadelle", "chipolata",
    ];
    const FISH: [&str; 37] = [
        "poisson", "poissons", "saumon", "thon", "cabillaud", "colin", "merlu", "lotte", "truite",
        "sardine", "sardines", "maquereau", "dorade", "daurade", "sole", "anchois", "crevette",
        "crevettes", "gambas", "moule", "moules", "saint", "calamar", "calamars", "seiche",
        "poulpe", "surimi", "huitre", "huitres", "crabe", "homard", "langoustine", "langoustines",
        "fumet", "nuoc", "bonite", "haddock",
    ];
    const PLANT: [&str; 10] = [
        "vegetal", "vegetale", "vegetaux", "vegetales", "vege", "veggie", "soja", "seitan", "tofu",
        "tempeh",
    ];
    let text = normalize(line).replace("pour le moule", "").replace("moule a ", "");
    // Chaque mot aussi sans son pluriel (« coquelets », « poitrines »).
    let ws: Vec<&str> = text.split(' ').flat_map(|w| [w, singular(w)]).collect();
    if ws.iter().any(|w| PLANT.contains(w)) {
        return (false, false, false);
    }
    let has = |list: &[&str]| ws.iter().any(|w| list.contains(w));
    // « saint » seul n'est un fruit de mer que dans « saint-jacques ».
    let fish = has(&FISH) && (text.contains("saint jacques") || ws.iter().any(|w| *w != "saint" && FISH.contains(w)));
    (has(&MEAT), has(&PORK), fish)
}

/// Lignes d'ingrédients d'une recette schema.org ; « sel, poivre » sans quantité en donne deux.
fn ingredient_lines(r: &Value) -> Vec<String> {
    r["recipeIngredient"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str())
        .flat_map(|l| {
            if leading_quantity(l).0.is_none() && (l.contains(',') || l.contains(" et ")) {
                l.split([','])
                    .flat_map(|p| p.split(" et "))
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            } else {
                vec![l.to_string()]
            }
        })
        .collect()
}

/// Recette schema.org → document au format des recettes Jow (lu par `catalog::trim`).
/// `None` si ce n'est pas un plat principal ou s'il manque les calories et protéines.
///
/// `previous` : la même recette déjà importée, dont on garde le titre, les envies et l'avis du
/// modèle sur le régime (seuls les ingrédients sont relus, sans redemander au modèle).
pub fn to_jow(url: &str, r: &Value, matcher: &mut Matcher, previous: Option<&Value>) -> Result<Option<Value>, String> {
    let category = r["recipeCategory"].to_string().to_lowercase();
    if !category.contains("plat") {
        return Ok(None);
    }
    let (Some(kcal), Some(protein)) = (
        as_number(&r["nutrition"]["calories"]),
        as_number(&r["nutrition"]["proteinContent"]),
    ) else {
        return Ok(None);
    };
    let covers = as_number(&r["recipeYield"]).filter(|y| *y >= 1.0).unwrap_or(4.0);
    let mut habits: HashMap<&str, bool> = DIETS.iter().map(|d| (*d, true)).collect();
    // Ligne sans équivalent Jow : son régime est inconnu.
    let mut unknown = false;
    let (mut constituents, mut basics) = (Vec::new(), Vec::new());
    let lines = ingredient_lines(r);
    for raw in &lines {
        let line = parse_line(raw);
        if line.name.is_empty() {
            continue;
        }
        let jow = matcher.find(&line.name)?;
        if let Some(j) = &jow {
            for d in DIETS {
                if j.habits.get(d) != Some(&true) {
                    habits.insert(d, false);
                }
            }
        }
        // Sans quantité (« sel », « poivre ») : ingrédient du placard, hors liste de courses.
        if line.quantity.is_none() && line.unit.is_none() {
            match &jow {
                Some(j) => basics.push(json!({
                    "ingredient": {"id": j.id, "name": j.name, "imageUrl": j.image_url},
                    "quantityPerCover": 0,
                    "unit": {"id": j.units[0].1, "name": j.units[0].0},
                    "isOptional": false,
                    "line": raw,
                })),
                None if NEUTRAL.iter().any(|n| normalize(&line.name).starts_with(n)) => {}
                None => unknown = true,
            }
            continue;
        }
        let (unit, factor) = line.unit.unwrap_or((PIECE.0, 1.0));
        let (mut unit_name, mut total) = (unit.to_string(), line.quantity.unwrap_or(1.0) * factor);
        let accepts = |name: &str| jow.as_ref().is_some_and(|j| j.units.iter().any(|(n, _)| n == name));
        // Poids pour un ingrédient vendu au volume (ou l'inverse) : 1 g ≈ 1 ml.
        let other = match unit_name.as_str() {
            "Kilogramme" => Some("Litre"),
            "Litre" => Some("Kilogramme"),
            _ => None,
        };
        if !accepts(&unit_name)
            && let Some(other) = other.filter(|o| accepts(o))
        {
            unit_name = other.to_string();
        }
        // Unité que Jow n'accepte pas pour cet ingrédient (« 1 bloc » de tofu, vendu au poids) :
        // le modèle local la traduit si on en a choisi un.
        if !accepts(&unit_name)
            && let Some(j) = &jow
            && let Some((q, u)) = matcher.convert(raw, j)
        {
            (unit_name, total) = (u, q);
        }
        let qty = total / covers;
        let unit_name = unit_name.as_str();
        let accepted = jow
            .as_ref()
            .and_then(|j| j.units.iter().find(|(n, _)| n == unit_name));
        match (&jow, accepted) {
            (Some(j), Some((_, unit_id))) => {
                constituents.push(json!({
                    "ingredient": {"id": j.id, "name": j.name, "imageUrl": j.image_url,
                                   "tastes": j.taste_ids.iter().map(|t| json!({"id": t})).collect::<Vec<_>>()},
                    "quantityPerCover": qty,
                    "unit": {"id": unit_id, "name": unit_name},
                    "isOptional": false,
                    "line": raw,
                }));
            }
            _ => {
                // Pas d'équivalent Jow utilisable : gardé en texte, régime inconnu donc écarté.
                let name = jow.as_ref().map(|j| j.name.clone()).unwrap_or(line.name.clone());
                if jow.is_none() && !NEUTRAL.iter().any(|n| normalize(&line.name).starts_with(n)) {
                    unknown = true;
                }
                let unit_id = UNITS
                    .iter()
                    .find(|u| u.0 == unit_name)
                    .map(|u| u.1)
                    .unwrap_or(PIECE.1);
                constituents.push(json!({
                    "ingredient": {"name": name},
                    "quantityPerCover": qty,
                    "unit": {"id": unit_id, "name": unit_name},
                    "isOptional": false,
                    "userText": raw,
                    "line": raw,
                }));
            }
        }
    }
    // Jow exige au moins 2 de ses ingrédients pour créer la recette (le texte libre ne compte pas).
    if constituents.iter().filter(|c| c["userText"].is_null()).count() < 2 {
        return Ok(None);
    }
    let original_title = previous
        .and_then(|p| p["originalTitle"].as_str())
        .map(String::from)
        .unwrap_or_else(|| clean_title(r["name"].as_str().unwrap_or_default()));
    let title = original_title.clone();
    let directions = steps(&r["recipeInstructions"]);
    // Le modèle local lit la recette telle qu'écrite : régime (en plus de celui des ingrédients
    // Jow) et envies. Sans lui, une ligne inconnue rend la recette incompatible avec les régimes.
    let rating = match previous {
        Some(prev) => Some(previous_rating(prev)),
        None => matcher.model.as_deref().and_then(|model| {
            crate::enrich::rate(model, &title, &lines, &directions).ok().flatten()
        }),
    };
    let mut envies = Vec::new();
    // Viande, porc, poisson : lus dans chaque ligne d'origine, sans dépendre du modèle (qui se
    // trompe parfois) ni de la traduction en ingrédient Jow (qui peut manquer).
    for raw in &lines {
        let (meat, pork, fish) = animal_kinds(raw);
        if meat || pork || fish {
            for d in ["vegetarian", "vegan"] {
                habits.insert(d, false);
            }
        }
        if meat || pork {
            habits.insert("pescatarian", false);
        }
        if pork {
            habits.insert("porkless", false);
        }
    }
    match &rating {
        Some(rating) => {
            // Le modèle ne décide que de ce que ce contrôle ne couvre pas : produits laitiers,
            // gluten, produits animaux pour le vegan.
            for d in ["vegan", "glutenFree", "dairyFree"] {
                if rating.diets.get(d) != Some(&true) {
                    habits.insert(d, false);
                }
            }
            // Plus de 900 kcal par portion n'est pas un repas équilibré, quoi qu'en dise le modèle.
            envies.extend(rating.envies.iter().filter(|e| *e != "balanced" || kcal <= 900.0).cloned());
        }
        // Sans modèle, une ligne sans équivalent Jow laisse ces trois régimes inconnus.
        None if unknown => {
            for d in ["vegan", "glutenFree", "dairyFree"] {
                habits.insert(d, false);
            }
        }
        None => {}
    }
    if protein >= 30.0 {
        envies.push("protein".to_string());
    }
    // Titre descriptif du modèle ; celui du site reste dans la fiche.
    let title = rating.as_ref().and_then(|r| r.title.clone()).unwrap_or(title);
    let model_diets = rating.as_ref().map(|r| r.diets.clone());
    // Ce qu'impliquent les régimes : vegan ⇒ végétarien ⇒ sans porc et pescétarien.
    if habits["vegan"] {
        habits.insert("vegetarian", true);
    }
    if habits["vegetarian"] {
        habits.insert("porkless", true);
        habits.insert("pescatarian", true);
    }
    let id = web_id(url);
    let rating = as_number(&r["aggregateRating"]["ratingValue"]);
    let count = as_number(&r["aggregateRating"]["reviewCount"])
        .or(as_number(&r["aggregateRating"]["ratingCount"]))
        .unwrap_or(0.0);
    let prep = minutes(&r["prepTime"]);
    let cook = minutes(&r["cookTime"]);
    let total = minutes(&r["totalTime"]).max(prep + cook);
    let composition = constituents
        .iter()
        .filter_map(|c| c["ingredient"]["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(json!({
        "id": id,
        "source": SOURCE,
        "url": url,
        "title": title,
        "originalTitle": original_title,
        "family": {"name": title},
        "isMainCourse": true,
        "isArchived": false,
        "description": r["description"].as_str().unwrap_or_default(),
        "nutritionFactsRaw": {"ENERC": kcal, "PRO": protein},
        "nutritionalFacts": [
            {"label": "Calories", "amount": kcal, "unit": "kcal"},
            {"label": "Protéines", "amount": protein, "unit": "g"},
        ],
        "preparationTime": prep,
        "cookingTime": cook,
        "totalPreparationAndCookingTime": total,
        "aggregateRating": rating.map(|r| r / 5.0).unwrap_or(0.5),
        "totalFeedbacks": if rating.is_some() { count } else { 0.0 },
        "minimumCoversRequired": 1,
        "eatingHabitsCompatibility": habits,
        "composition": composition,
        "constituents": constituents,
        "additionalConstituents": basics,
        "directions": directions.iter().map(|s| json!({"label": s})).collect::<Vec<_>>(),
        "envies": envies,
        // Pour relire les ingrédients plus tard sans réseau ni modèle.
        "source": r,
        "modelDiets": model_diets,
        "imageUrl": image(&r["image"]),
    })))
}

// ---------- Recherche ----------

pub enum Progress {
    Message(String),
    Step(usize, usize),
    /// Recette lue et convertie (plat principal avec valeurs nutritionnelles), dès qu'elle l'est.
    Found(Value),
    Done(Result<(), String>),
}

/// Recherche automatique : activée ou non.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub auto: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { auto: true }
    }
}

impl Settings {
    pub fn load() -> Self {
        store::read_json(SETTINGS).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        store::write_json(SETTINGS, self)
    }
}

/// Ce que la recherche a déjà parcouru : dernière page lue par mot-clé, recettes déjà lues.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SearchLog {
    pages: HashMap<String, u32>,
    seen: HashSet<String>,
    /// Mots-clés dont toutes les pages ont été lues.
    exhausted: HashSet<String>,
    /// Recettes trouvées mais pas encore lues : une recherche interrompue les reprend d'abord.
    pending: Vec<String>,
}

/// Page de résultats d'une recherche : `Ok(None)` si elle n'existe pas (au-delà de la dernière).
fn results_page(http: &reqwest::blocking::Client, query: &str, page: u32) -> Result<Option<Vec<String>>, String> {
    let url = format!(
        "https://www.marmiton.org/recettes/recherche.aspx?aqt={}&page={page}",
        url_encode(query)
    );
    let resp = http.get(&url).send().map_err(|e| e.to_string())?;
    match resp.status().as_u16() {
        404 | 410 => Ok(None),
        s if !(200..300).contains(&s) => Err(format!("{url} : HTTP {s}")),
        _ => {
            let links = marmiton_results(&resp.text().map_err(|e| e.to_string())?);
            Ok((!links.is_empty()).then_some(links))
        }
    }
}

/// Renomme une fois les recettes importées avant les titres du modèle (sans `originalTitle`).
/// Chaque recette renommée est renvoyée telle qu'elle entre au catalogue ; s'arrête si Ollama
/// ne répond pas.
pub fn retitle(model: String, ids: Vec<String>, tx: Sender<Recipe>) {
    for id in ids {
        let Some(mut doc) = crate::catalog::read_doc(&id) else {
            continue;
        };
        if doc.get("originalTitle").is_some() {
            continue;
        }
        let title = doc["title"].as_str().unwrap_or_default().to_string();
        let texts = |key: &str, field: &str| -> Vec<String> {
            doc[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.pointer(field).and_then(|v| v.as_str()).map(String::from))
                .collect()
        };
        let lines = texts("constituents", "/ingredient/name");
        let directions = texts("directions", "/label");
        let Ok(rating) = crate::enrich::rate(&model, &title, &lines, &directions) else {
            return;
        };
        let new = rating.and_then(|r| r.title).unwrap_or(title.clone());
        doc["originalTitle"] = json!(title);
        doc["title"] = json!(new);
        doc["family"]["name"] = json!(new);
        if let Ok(recipe) = crate::catalog::add_web(&doc)
            && tx.send(recipe).is_err()
        {
            return;
        }
    }
}

/// Relit les ingrédients des recettes importées avec les règles actuelles, sans redemander au
/// modèle (titre, envies et son avis sur le régime sont gardés). La fiche d'origine est relue sur
/// le site seulement si elle n'est pas enregistrée dans la recette ; fiches et ingrédients Jow
/// sont lus sur plusieurs fils. Chaque recette relue est envoyée par `Found`.
pub fn refresh_imported(ids: Vec<String>, model: Option<String>, tx: Sender<Progress>) {
    let result = (|| -> Result<(), String> {
        let docs: Vec<Value> = ids.iter().filter_map(|id| crate::catalog::read_doc(id)).collect();
        // Fiches d'origine : enregistrées, ou relues sur le site (4 fils, une page par seconde chacun).
        let missing: Vec<&Value> = docs.iter().filter(|d| !d["source"].is_object()).collect();
        let _ = tx.send(Progress::Message(format!("Relecture de {} fiches Marmiton…", missing.len())));
        let done = std::sync::atomic::AtomicUsize::new(0);
        let fetched: HashMap<String, Value> = thread::scope(|s| {
            let handles: Vec<_> = missing
                .chunks(missing.len().div_ceil(4).max(1))
                .map(|part| {
                    let (tx, done, total) = (tx.clone(), &done, missing.len());
                    s.spawn(move || {
                        let http = http();
                        let mut out = Vec::new();
                        for d in part {
                            let url = d["url"].as_str().unwrap_or_default();
                            if let Some(schema) = get_text(&http, url).ok().and_then(|p| schema_recipe(&p)) {
                                out.push((d["id"].as_str().unwrap_or_default().to_string(), schema));
                            }
                            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                            let _ = tx.send(Progress::Step(n, total));
                            thread::sleep(Duration::from_secs(1));
                        }
                        out
                    })
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        let source = |d: &Value| -> Option<Value> {
            if d["source"].is_object() {
                Some(d["source"].clone())
            } else {
                fetched.get(d["id"].as_str()?).cloned()
            }
        };
        let mut matcher = Matcher::new(model);
        let names: Vec<String> = docs
            .iter()
            .filter_map(source)
            .flat_map(|s| ingredient_lines(&s))
            .map(|l| parse_line(&l).name)
            .collect();
        let _ = tx.send(Progress::Message(format!("Recherche des ingrédients chez Jow ({} lignes)…", names.len())));
        matcher.prefetch(&names)?;
        for (i, d) in docs.iter().enumerate() {
            let _ = tx.send(Progress::Step(i, docs.len()));
            let (Some(schema), Some(url)) = (source(d), d["url"].as_str()) else {
                continue;
            };
            if let Some(doc) = to_jow(url, &schema, &mut matcher, Some(d))? {
                let _ = tx.send(Progress::Found(doc));
            }
        }
        matcher.save();
        Ok(())
    })();
    let _ = tx.send(Progress::Done(result));
}

/// Un des termes n'a encore jamais été cherché (ni épuisé).
pub fn unexplored(queries: &[String]) -> bool {
    let log: SearchLog = store::read_json(SEARCH_LOG).unwrap_or_default();
    queries
        .iter()
        .any(|q| !log.pages.contains_key(q) && !log.exhausted.contains(q))
}

/// Oublie les pages et recettes déjà lues : la prochaine recherche repart de la page 1 et relit
/// tout (les recettes déjà au catalogue sont reconnues et ne sont pas ajoutées deux fois).
pub fn reset_log() -> Result<(), String> {
    store::write_json(SEARCH_LOG, &SearchLog::default())
}

/// Lit la page suivante de chaque recherche Marmiton et convertit les recettes jamais lues.
/// `stop` passé à vrai : la recherche s'arrête entre deux pages, journal à jour (les recettes
/// restantes y sont gardées « à lire »).
pub fn search(queries: Vec<String>, model: Option<String>, stop: Arc<AtomicBool>, tx: Sender<Progress>) {
    let stopped = || stop.load(Ordering::Relaxed);
    // Vrai si c'était une reprise : la même recherche enchaîne alors sur de nouvelles pages.
    let once = || -> Result<bool, String> {
        let http = http();
        let mut log: SearchLog = store::read_json(SEARCH_LOG).unwrap_or_default();
        // Recherche précédente interrompue : on finit ses recettes avant de lire d'autres pages.
        let resuming = !log.pending.is_empty();
        let mut urls = std::mem::take(&mut log.pending);
        // Un mot-clé en échec ne fait pas échouer les autres ; seulement si aucun n'a répondu.
        let (mut answered, mut last_error) = (resuming, None);
        let mut turn: Vec<&String> = queries.iter().filter(|q| !log.exhausted.contains(*q)).collect();
        turn.sort_by_key(|q| log.pages.get(*q).copied().unwrap_or(0)); // stable : ordre de la liste à égalité
        turn.truncate(if resuming { 0 } else { QUERIES_PER_RUN });
        for q in turn {
            if stopped() {
                return Ok(false);
            }
            let page = log.pages.get(q).copied().unwrap_or(0) + 1;
            let _ = tx.send(Progress::Message(format!("Recherche « {q} » sur Marmiton (page {page})…")));
            match results_page(&http, q, page) {
                Ok(Some(links)) => {
                    answered = true;
                    log.pages.insert(q.clone(), page);
                    for u in links {
                        if !log.seen.contains(&u) && !urls.contains(&u) {
                            urls.push(u);
                        }
                    }
                }
                Ok(None) => {
                    answered = true;
                    log.exhausted.insert(q.clone());
                }
                Err(e) => last_error = Some(e),
            }
            thread::sleep(DELAY);
        }
        if let (false, Some(e)) = (answered, last_error) {
            return Err(e);
        }
        if resuming {
            let _ = tx.send(Progress::Message("Reprise de la lecture interrompue…".into()));
        }
        log.pending = urls.clone();
        store::write_json(SEARCH_LOG, &log)?;
        let mut matcher = Matcher::new(model.clone());
        for (i, url) in urls.iter().enumerate() {
            if stopped() {
                return Ok(false);
            }
            let _ = tx.send(Progress::Step(i, urls.len()));
            if let Ok(page) = get_text(&http, url) {
                thread::sleep(DELAY);
                if let Some(schema) = schema_recipe(&page)
                    && let Some(doc) = to_jow(url, &schema, &mut matcher, crate::catalog::read_doc(&web_id(url)).as_ref())?
                {
                    let _ = tx.send(Progress::Found(doc));
                }
                log.seen.insert(url.clone());
            }
            // Journal à jour à chaque recette : une recherche interrompue reprend où elle en était.
            // (Une page illisible sort de la liste sans être marquée lue.)
            log.pending.retain(|u| u != url);
            store::write_json(SEARCH_LOG, &log)?;
        }
        matcher.save();
        Ok(resuming)
    };
    let result = loop {
        match once() {
            Ok(true) if !stopped() => continue,
            other => break other.map(|_| ()),
        }
    };
    let _ = tx.send(Progress::Done(result));
}

/// Mots d'un titre, sans ordre, accents, pluriel ni petits mots : « Braisé de bœuf aux carottes »
/// et « Bœuf braisé aux carottes » donnent la même clé.
fn title_key(title: &str) -> Vec<String> {
    const SMALL: [&str; 10] = ["aux", "les", "des", "une", "avec", "sur", "par", "facon", "maison", "recette"];
    let mut key: Vec<String> = words(title)
        .into_iter()
        .filter(|w| !SMALL.contains(&w.as_str()))
        .collect();
    key.sort();
    key.dedup();
    key
}

/// Recette du catalogue qui est déjà ce plat : même titre (aux mots près), ou mêmes ingrédients
/// (au moins 80 %).
pub fn duplicate_of<'a>(catalog: &'a [Recipe], r: &Recipe) -> Option<&'a Recipe> {
    let names = |r: &Recipe| -> HashSet<String> {
        r.ingredients
            .iter()
            .filter(|i| !i.optional)
            .map(|i| normalize(&i.name))
            .collect()
    };
    let title = title_key(&r.title);
    let mine = names(r);
    catalog.iter().find(|other| {
        if other.id == r.id {
            return false;
        }
        if !title.is_empty() && title_key(&other.title) == title {
            return true;
        }
        let theirs = names(other);
        let common = mine.intersection(&theirs).count();
        let union = mine.union(&theirs).count();
        mine.len() >= 3 && theirs.len() >= 3 && common as f64 >= 0.8 * union as f64
    })
}

// ---------- Envoi à Jow ----------

/// Corps de création d'une recette perso Jow (POST /recipes/uploaded).
pub fn upload_body(doc: &Value, covers: u32) -> Value {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    // Jow n'accepte que ses ingrédients avec une quantité : le reste (lignes sans équivalent,
    // ingrédients du placard) est rappelé dans une première étape.
    let (mut known, mut extra) = (Vec::new(), Vec::new());
    for c in doc["constituents"].as_array().into_iter().flatten() {
        let qty = (c["quantityPerCover"].as_f64().unwrap_or(0.0) * 1000.0).round() / 1000.0;
        match (c["ingredient"]["id"].as_str(), c["userText"].as_str()) {
            (Some(id), None) if qty > 0.0 => known.push(json!({
                "ingredient": id, "quantityPerCover": qty, "unit": c["unit"]["id"]
            })),
            (_, text) => extra.push(text.or(c["ingredient"]["name"].as_str()).unwrap_or("?").to_string()),
        }
    }
    extra.extend(
        doc["additionalConstituents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["ingredient"]["name"].as_str().map(str::to_lowercase)),
    );
    let mut directions: Vec<Value> = Vec::new();
    if !extra.is_empty() {
        directions.push(json!({
            "label": cut(&format!("À prévoir aussi : {}.", extra.join(", ")), 350),
            "involvedIngredients": []
        }));
    }
    directions.extend(doc["directions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["label"].as_str())
        .map(|l| json!({"label": cut(l, 350), "involvedIngredients": []})));
    directions.push(json!({
        "label": cut(&format!("Recette d'origine : {}", doc["url"].as_str().unwrap_or_default()), 350),
        "involvedIngredients": []
    }));
    // Jow refuse un temps de préparation nul (erreur 500) : à défaut, le temps total, ou 10 min.
    let preparation = [&doc["preparationTime"], &doc["totalPreparationAndCookingTime"]]
        .iter()
        .filter_map(|v| v.as_u64())
        .find(|t| *t > 0)
        .unwrap_or(10);
    json!({
        "title": cut(doc["title"].as_str().unwrap_or("Recette"), 50),
        "userCoversCount": covers.clamp(1, 20),
        "staticCoversCount": false,
        "recipeFamily": MAIN_FAMILY,
        "requiredTools": [],
        "preparationTime": preparation,
        "cookingTime": doc["cookingTime"],
        "restingTime": 0,
        "constituents": known,
        "additionalConstituents": [],
        "userConstituents": [],
        "directions": directions,
        "tip": "",
    })
}

/// Photo d'une recette en JPEG (seul format accepté par Jow avec le PNG), 1 600 px de côté au plus.
fn jpeg_photo(url: &str) -> Result<Vec<u8>, String> {
    let bytes = http()
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.bytes())
        .map_err(|e| e.to_string())?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    if img.width().max(img.height()) > 1600 {
        img = img.resize(1600, 1600, image::imageops::FilterType::Lanczos3);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img.to_rgb8())
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85))
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Identifiant Jow de la recette importée `id`, créée dans le compte Jow si besoin.
pub fn ensure_uploaded(client: &Client, token: &str, id: &str, covers: u32) -> Result<String, String> {
    let mut map: HashMap<String, String> = store::read_json(UPLOADED).unwrap_or_default();
    let existing = client.uploaded_recipe_ids(token)?;
    if let Some(jow_id) = map.get(id).filter(|j| existing.contains(*j)) {
        return Ok(jow_id.clone());
    }
    let doc = crate::catalog::read_doc(id).ok_or(format!("recette {id} introuvable"))?;
    let mut body = upload_body(&doc, covers);
    // La photo du site si elle se télécharge et passe chez Jow ; sinon la recette part sans.
    if let Some(path) = doc["imageUrl"]
        .as_str()
        .filter(|u| u.starts_with("http"))
        .and_then(|url| jpeg_photo(url).ok())
        .and_then(|jpeg| client.upload_recipe_image(token, jpeg).ok())
    {
        body["imageUrl"] = json!(path);
    }
    let title = doc["title"].as_str().unwrap_or(id);
    let jow_id = client
        .upload_recipe(token, &body)
        .map_err(|e| format!("Jow refuse de créer la recette importée « {title} » : {e}"))?;
    map.insert(id.to_string(), jow_id.clone());
    store::write_json(UPLOADED, &map)?;
    Ok(jow_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(q: Option<f64>, unit: Option<(&'static str, f64)>, name: &str) -> Line {
        Line { quantity: q, unit, name: name.into() }
    }

    #[test]
    fn parses_french_ingredient_lines() {
        let g = Some(("Kilogramme", 0.001));
        assert_eq!(parse_line("600 g de tomates fraiches (ou 500 g de pulpe)"), line(Some(600.0), g, "tomates fraiches"));
        assert_eq!(parse_line("2 cuillères à soupe d'huile d'olive"), line(Some(2.0), Some(("Cuillère à soupe", 1.0)), "huile d'olive"));
        assert_eq!(parse_line("1 poivron vert"), line(Some(1.0), None, "poivron vert"));
        assert_eq!(parse_line("1/2 cc de cumin"), line(Some(0.5), Some(("Cuillère à café", 1.0)), "cumin"));
        assert_eq!(parse_line("1,5 l de bouillon"), line(Some(1.5), Some(("Litre", 1.0)), "bouillon"));
        assert_eq!(parse_line("20 cl de crème"), line(Some(20.0), Some(("Litre", 0.01)), "crème"));
        assert_eq!(parse_line("3 gousses d’ail"), line(Some(3.0), Some(("Gousse", 1.0)), "ail"));
        assert_eq!(parse_line("sel"), line(None, None, "sel"));
        assert_eq!(parse_line("1 gros oignon"), line(Some(1.0), None, "oignon"));
        assert_eq!(parse_line("2 gourmandises"), line(Some(2.0), None, "gourmandises"), "« g » seul n'est pas l'unité");
        assert_eq!(parse_line("1 boîte de 400 g de pois chiches égouttés"), line(Some(400.0), g, "pois chiches"));
        assert_eq!(parse_line("2 boîtes de 250 g de tofu"), line(Some(500.0), g, "tofu"));
        assert_eq!(parse_line("1 bloc de tofu nature"), line(Some(1.0), None, "tofu nature"));
        assert_eq!(parse_line("2 oignons émincés"), line(Some(2.0), None, "oignons"));
        assert_eq!(parse_line("400 g de boeuf haché"), line(Some(400.0), g, "boeuf haché"));
        assert_eq!(parse_line("0.25 boule de céleri (150 g)"), line(Some(150.0), g, "céleri"));
        assert_eq!(parse_line("4 poignées de choux de bruxelles (300 - 350 gr)"), line(Some(300.0), g, "choux de bruxelles"));
        assert_eq!(parse_line("2 boîtes de tomates pelées (400 g)"), line(Some(800.0), g, "tomates pelées"));
        assert_eq!(parse_line("1 bouquet garni"), line(Some(1.0), None, "bouquet garni"));
        assert_eq!(parse_line("1 bonne cuillère à soupe d'huile d'olive"), line(Some(1.0), Some(("Cuillère à soupe", 1.0)), "huile d'olive"));
        assert_eq!(parse_line("petits pois surgelés"), line(None, None, "petits pois surgelés"));
        assert_eq!(parse_line("500 g de petit salé"), line(Some(500.0), g, "petit salé"));
        assert_eq!(parse_line("1 grosse pincée de sel"), line(Some(1.0), Some(("Pincée", 1.0)), "sel"));
        assert_eq!(parse_line("1 petite boîte de champignons de Paris"), line(Some(1.0), None, "champignons de paris"));
        assert_eq!(parse_line("0.5 cuillère de thé de thym"), line(Some(0.5), Some(("Cuillère à café", 1.0)), "thym"));
        assert_eq!(parse_line("1 filet d'huile d'olive"), line(Some(1.0), Some(("Cuillère à soupe", 1.0)), "huile d'olive"));
        assert_eq!(parse_line("1 cuillère à soupe rase de cumin"), line(Some(1.0), Some(("Cuillère à soupe", 1.0)), "cumin"));
        assert_eq!(parse_line("2 tablettes de bouillon de poule dégraissé"), line(Some(2.0), None, "bouillon de poule"));
        assert_eq!(parse_line("0.5 botte de basilic"), line(Some(0.5), Some(("Bouquet", 1.0)), "basilic"));
        assert_eq!(canonical("jaunes d'oeuf"), "oeuf");
        assert_eq!(parse_line("1 cube de Volaille"), line(Some(1.0), None, "bouillon de volaille"));
        assert_eq!(parse_line("300 g de Volaille"), line(Some(300.0), g, "volaille"));
        assert_eq!(parse_line("1 cube de bouillon de volaille dissout dans 1/2 verre d'eau"), line(Some(1.0), None, "bouillon de volaille"));
        assert_eq!(canonical("bouillon culinaire"), "bouillon de légumes");
        assert_eq!(canonical("cubes de bouillon"), "bouillon de légumes");
        assert_eq!(canonical("bouillon de volaille"), "bouillon de volaille");
        assert_eq!(parse_line("2 cuillères d'huile"), line(Some(2.0), Some(("Cuillère à soupe", 1.0)), "huile"));
        assert_eq!(parse_line("1 courgette coupée en dés"), line(Some(1.0), None, "courgette coupée"));
        assert_eq!(parse_line("1 boîte de tomates pelées (400 g)"), line(Some(400.0), g, "tomates pelées"));
        assert_eq!(parse_line("1 c. à thé de sel"), line(Some(1.0), Some(("Cuillère à café", 1.0)), "sel"));
        assert_eq!(parse_line("demi concombre"), line(Some(0.5), None, "concombre"));
        assert_eq!(parse_line("1 noix de beurre"), line(Some(1.0), None, "beurre"));
        assert_eq!(parse_line("4 carrés de sucre"), line(Some(4.0), None, "sucre"));
        assert_eq!(parse_line("1 carré frais"), line(Some(1.0), None, "carré frais"));
    }

    #[test]
    fn spots_same_dish_already_in_catalog() {
        let recipe = |id: &str, title: &str, ingredients: &[&str]| -> Recipe {
            let doc = json!({
                "id": id, "title": title, "constituents": ingredients.iter().map(|n| json!({
                    "ingredient": {"name": n}, "quantityPerCover": 0.1, "unit": {"name": "Kilogramme"}
                })).collect::<Vec<_>>()
            });
            crate::catalog::trim(&doc).unwrap()
        };
        let catalog = vec![
            recipe("a", "Chili sin carne", &["Haricots rouges (sec)", "Tomate", "Oignon rouge", "Maïs (conserve)", "Cumin (moulu)"]),
            recipe("b", "Dal de lentilles corail", &["Lentilles corail", "Lait de coco", "Curry (poudre)"]),
        ];
        let same_title = recipe("web-1", "Dal de Lentilles Corail !", &["Lentilles corail", "Épinards"]);
        assert_eq!(duplicate_of(&catalog, &same_title).map(|r| r.id.as_str()), Some("b"));
        let same_food = recipe("web-2", "Chili con tofu", &["Haricots rouges (sec)", "Tomate", "Oignon rouge", "Maïs (conserve)", "Cumin (moulu)"]);
        assert_eq!(duplicate_of(&catalog, &same_food).map(|r| r.id.as_str()), Some("a"));
        let reworded = recipe("web-4", "Dal lentilles corail", &["Lentilles corail", "Tomate"]);
        assert_eq!(duplicate_of(&catalog, &reworded).map(|r| r.id.as_str()), Some("b"));
        let plural = recipe("web-5", "Chilis sin carne", &["Riz"]);
        assert_eq!(duplicate_of(&catalog, &plural).map(|r| r.id.as_str()), Some("a"));
        let other = recipe("web-3", "Curry de pois chiches", &["Pois chiches (secs)", "Tomate", "Curry (poudre)"]);
        assert!(duplicate_of(&catalog, &other).is_none());
    }

    #[test]
    fn refuses_products_made_from_the_ingredient() {
        assert!(!same_ingredient("sarrasin", "Crozets au sarrasin"));
        assert!(!same_ingredient("poireaux", "Soupe poireaux pomme de terre"));
        assert!(!same_ingredient("sésame", "Tofu (sésame)"));
        assert!(same_ingredient("tomates fraiches", "Tomate"));
        assert!(same_ingredient("jus de citron", "Citron (jus)"));
        assert!(same_ingredient("steak haché", "Bœuf (steak haché frais)"));
        assert!(same_ingredient("farine de sarrasin", "Farine de Sarrasin"));
        assert!(same_ingredient("concentré de tomate", "Tomate (concentré)"));
        assert!(same_ingredient("gousses d'ail", "Ail") || same_ingredient("ail", "Ail"));
        assert!(same_ingredient("coquillettes", "Pâtes (coquillettes)"));
        assert!(same_ingredient("pesto", "Sauce pesto"));
        assert!(same_ingredient("butternut", "Courge butternut"));
        assert!(!same_ingredient("poitrine fumée", "Truite fumée"));
        assert!(!same_ingredient("germes de soja", "Graines de soja"));
        assert!(!same_ingredient("steaks de soja à la tomate", "Tomate"));
        assert!(same_ingredient("filets de saumon", "Saumon (pavé)"));
        assert!(same_ingredient("purée de tomate", "Tomate (purée)"));
        assert!(same_ingredient(&canonical("steaks de soja à la tomate"), "Steak végétal"));
        assert_eq!(canonical("pâtes à lasagnes"), "lasagnes");
    }

    #[test]
    fn spots_meat_pork_and_fish_in_lines() {
        assert_eq!(animal_kinds("1 kg de noix de veau"), (true, false, false));
        assert_eq!(animal_kinds("4 tranches de speck (épaule de porc fumée)"), (false, true, false));
        assert_eq!(animal_kinds("400 blanquette de dinde"), (true, false, false));
        assert_eq!(animal_kinds("200 g de noix de Saint-Jacques"), (false, false, true));
        assert_eq!(animal_kinds("30 g de beurre + beurre pour le moule"), (false, false, false));
        assert_eq!(animal_kinds("4 steaks de soja à la tomate"), (false, false, false));
        assert_eq!(animal_kinds("200 g de lardons végétaux"), (false, false, false));
        assert_eq!(animal_kinds("1 oignon nouveau"), (false, false, false));
        assert_eq!(animal_kinds("200 g de semoule"), (false, false, false));
        assert_eq!(animal_kinds("1 cube de bouillon de volaille"), (true, false, false));
        assert_eq!(animal_kinds("3 coquelets (fermiers)"), (true, false, false));
        assert_eq!(animal_kinds("200 g de poitrine fumée"), (false, true, false));
    }

    #[test]
    fn prefers_close_ingredient_names() {
        assert!(closeness("poireaux", "Poireau") > closeness("poireaux", "Soupe poireaux pomme de terre"));
        assert!(closeness("sésame", "Graines de sésame") > closeness("sésame", "Tofu (sésame)"));
        assert!(closeness("tofu nature", "Tofu (nature)") > closeness("tofu nature", "Tofu (fumé)"));
        assert!(closeness("purée de tomate", "Tomate (purée)") > closeness("purée de tomate", "Purée d'amande"));
        assert!(closeness("lasagnes", "Lasagnes (frais)") > closeness("lasagnes", "Pâtes (spaghetti)"));
    }

    #[test]
    fn reads_durations_and_titles() {
        assert_eq!(minutes(&json!("PT1H20M")), 80);
        assert_eq!(minutes(&json!("PT45M")), 45);
        assert_eq!(clean_title("Chili con tofu : la meilleure recette"), "Chili con tofu");
        assert_eq!(normalize("Blanquette  de Poulet, express !"), "blanquette de poulet express");
        assert_eq!(normalize("Bœuf à l'échalote"), "boeuf a l echalote");
    }

    #[test]
    fn finds_result_links_and_schema() {
        let html = r#"<a href="/recettes/recette_buche_1.aspx">x</a>
            <div class="card-content card-content--auto"><a href="/recettes/recette_chili_172359.aspx">Chili</a></div>
            <script type="application/ld+json">{"@graph":[{"@type":"Recipe","name":"Chili"}]}</script>"#;
        assert_eq!(marmiton_results(html), vec!["https://www.marmiton.org/recettes/recette_chili_172359.aspx"]);
        assert_eq!(schema_recipe(html).unwrap()["name"], "Chili");
    }
}

#[cfg(test)]
mod real {
    use super::*;

    /// Recherche réelle (réseau) : `cargo test web_search_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn web_search_real() {
        // Sans passer par `search`, pour ne pas toucher au journal des recherches de l'app.
        let http = http();
        let model = std::env::var("LLM").ok().or(crate::llm::Settings::load().model);
        let mut matcher = Matcher::new(model);
        let mut docs = Vec::new();
        for q in ["tofu", "pois chiches"] {
            let html = get_text(&http, &format!("https://www.marmiton.org/recettes/recherche.aspx?aqt={}", url_encode(q))).unwrap();
            for url in marmiton_results(&html).into_iter().take(10) {
                let page = get_text(&http, &url).unwrap();
                thread::sleep(DELAY);
                if let Some(doc) = schema_recipe(&page).and_then(|s| to_jow(&url, &s, &mut matcher, None).unwrap()) {
                    docs.push(doc);
                }
            }
        }
        matcher.save();
        let catalog = crate::catalog::load();
        println!("{} plats convertis", docs.len());
        for d in &docs {
            let r = crate::catalog::trim(d).unwrap();
            println!(
                "\n{} — {} kcal, {} g prot., végé {}, sans porc {}, envies {:?}, doublon: {:?}",
                r.title, r.kcal, r.protein, r.habits["vegetarian"], r.habits["porkless"], r.tags,
                duplicate_of(&catalog, &r).map(|o| &o.title)
            );
            for c in d["constituents"].as_array().unwrap() {
                println!("   {:>7.3} {:<16} {}{}", c["quantityPerCover"].as_f64().unwrap(), c["unit"]["name"].as_str().unwrap(),
                    c["ingredient"]["name"].as_str().unwrap(), c["userText"].as_str().map(|t| format!("   [texte libre : {t}]")).unwrap_or_default());
            }
        }
    }
}

#[cfg(test)]
mod upload_real {
    use super::*;

    /// Crée la recette importée dans Jow, la relit puis la supprime (réseau, compte réel).
    #[test]
    #[ignore]
    fn upload_real() {
        // Une recette déjà importée dont la photo existe encore.
        let doc = std::fs::read_dir(crate::store::path("web/recipes"))
            .unwrap()
            .flatten()
            .filter_map(|e| crate::catalog::read_doc(e.file_name().to_string_lossy().trim_end_matches(".json.gz")))
            .find(|d| d["imageUrl"].as_str().is_some_and(|u| jpeg_photo(u).is_ok()))
            .expect("aucune recette importée avec photo");
        println!("recette : {}", doc["title"]);
        let client = Client::new();
        let token = client.access_token().unwrap();
        let mut body = upload_body(&doc, 2);
        let jpeg = jpeg_photo(doc["imageUrl"].as_str().unwrap()).expect("photo");
        let path = client.upload_recipe_image(&token, jpeg).expect("envoi de la photo");
        println!("photo envoyée : {path}");
        body["imageUrl"] = json!(path);
        let id = client.upload_recipe(&token, &body).expect("création");
        let list = client
            .call(Method::GET, "/recipes/uploaded?start=0&limit=100", Some(&token), None)
            .unwrap();
        let r = list["recipes"].as_array().unwrap().iter().find(|r| r["id"] == id.as_str()).unwrap().clone();
        let _ = client.call(Method::DELETE, &format!("/recipes/uploaded/{id}"), Some(&token), None);
        println!("envoyé : {} ingrédients Jow, {} étapes, 1re : {}",
            body["constituents"].as_array().unwrap().len(), body["directions"].as_array().unwrap().len(), body["directions"][0]["label"]);
        println!("photo relue : {:?}", r["imageUrl"]);
        println!("relu : titre {:?}, {} ingrédients Jow, {} texte libre, {} placard, {} étapes, végé {:?}",
            r["title"], r["constituents"].as_array().map_or(0, |a| a.len()), r["userConstituents"].as_array().map_or(0, |a| a.len()),
            r["additionalConstituents"].as_array().map_or(0, |a| a.len()), r["directions"].as_array().map_or(0, |a| a.len()),
            r["eatingHabitsCompatibility"]["vegetarian"]);
        let left = client.uploaded_recipe_ids(&token).unwrap();
        assert!(!left.contains(&id), "recette de test non supprimée");
        println!("supprimée : oui");
    }
}

#[cfg(test)]
mod pages_real {
    /// Au-delà de la dernière page, Marmiton répond 404 : le mot-clé est épuisé, pas en erreur.
    #[test]
    #[ignore]
    fn missing_page_is_not_an_error() {
        let http = super::http();
        assert!(super::results_page(&http, "tempeh", 1).unwrap().is_some_and(|l| !l.is_empty()));
        assert_eq!(super::results_page(&http, "tempeh", 999).unwrap(), None);
    }
}

#[cfg(test)]
mod titles_real {
    /// Titres proposés pour quelques recettes importées, sans rien modifier.
    #[test]
    #[ignore]
    fn titles_real() {
        let model = crate::llm::Settings::load().model.expect("modèle");
        let dir = crate::store::path("web/recipes");
        for entry in std::fs::read_dir(dir).unwrap().flatten().take(10) {
            let id = entry.file_name().to_string_lossy().trim_end_matches(".json.gz").to_string();
            let doc = crate::catalog::read_doc(&id).unwrap();
            let texts = |key: &str, field: &str| -> Vec<String> {
                doc[key].as_array().into_iter().flatten()
                    .filter_map(|c| c.pointer(field).and_then(|v| v.as_str()).map(String::from)).collect()
            };
            let title = doc["title"].as_str().unwrap();
            let r = crate::enrich::rate(&model, title, &texts("constituents", "/ingredient/name"), &texts("directions", "/label")).unwrap();
            println!("{title}  →  {:?}", r.and_then(|r| r.title));
        }
    }
}

#[cfg(test)]
mod same_real {
    use super::*;
    /// Correspondances en cache désormais refusées : `cargo test refused_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn refused_real() {
        let cache: HashMap<String, Option<JowIngredient>> = crate::store::read_json(super::INGREDIENTS).unwrap();
        let (mut kept, mut refused) = (0, vec![]);
        for (k, v) in &cache {
            if let Some(j) = v {
                if super::same_ingredient(k, &j.name) { kept += 1 } else { refused.push(format!("{k} → {}", j.name)) }
            }
        }
        refused.sort();
        println!("{kept} gardées, {} refusées :\n{}", refused.len(), refused.join("\n"));
    }
}

#[cfg(test)]
mod photo_real {
    /// Photo d'une recette importée convertie en JPEG, sans rien envoyer à Jow.
    #[test]
    #[ignore]
    fn photo_real() {
        let dir = crate::store::path("web/recipes");
        let entry = std::fs::read_dir(dir).unwrap().flatten().next().unwrap();
        let id = entry.file_name().to_string_lossy().trim_end_matches(".json.gz").to_string();
        let doc = crate::catalog::read_doc(&id).unwrap();
        let url = doc["imageUrl"].as_str().unwrap();
        let jpeg = super::jpeg_photo(url).unwrap();
        let img = image::load_from_memory(&jpeg).unwrap();
        println!("{url} → JPEG {} Ko, {}×{}", jpeg.len() / 1024, img.width(), img.height());
        assert!(jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.len() < 10 * 1024 * 1024);
    }
}

#[cfg(test)]
mod dup_real {
    /// Recettes importées qui doublonnent une recette Jow ou une importée plus ancienne.
    #[test]
    #[ignore]
    fn dup_real() {
        let catalog = crate::catalog::load();
        let (jow, mut web): (Vec<_>, Vec<_>) = catalog.into_iter().partition(|r| r.source != super::SOURCE);
        web.sort_by_key(|r| r.id.trim_start_matches("web-").parse::<u64>().unwrap_or(0));
        let mut kept = jow.clone();
        let mut dups = 0;
        for r in web {
            match super::duplicate_of(&kept, &r) {
                Some(o) => { dups += 1; println!("DOUBLON {}  {}  ≈  {} ({})", r.id, r.title, o.title, if o.source == super::SOURCE { "importée" } else { "Jow" }); }
                None => kept.push(r),
            }
        }
        println!("{dups} doublons");
    }
}

#[cfg(test)]
mod one_real {
    /// Ingrédients d'une fiche lue maintenant (`URL=…`), sans rien enregistrer.
    #[test]
    #[ignore]
    fn one_real() {
        let url = std::env::var("URL").unwrap();
        let page = super::get_text(&super::http(), &url).unwrap();
        let mut matcher = super::Matcher::new(std::env::var("LLM").ok());
        matcher.cache.clear();
        let doc = super::to_jow(&url, &super::schema_recipe(&page).unwrap(), &mut matcher, None).unwrap().unwrap();
        println!("{} (végé {})", doc["title"], doc["eatingHabitsCompatibility"]["vegetarian"]);
        for c in doc["constituents"].as_array().unwrap() {
            println!("   {:>6.3} {:<17} {}{}", c["quantityPerCover"].as_f64().unwrap(), c["unit"]["name"].as_str().unwrap(),
                c["ingredient"]["name"].as_str().unwrap(), c["userText"].as_str().map(|t| format!("   [texte libre : {t}]")).unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod affected_real {
    use super::*;

    /// Correspondances de l'ancien cache que les règles actuelles changent, et recettes concernées.
    #[test]
    #[ignore]
    fn affected_real() {
        let old: HashMap<String, Option<JowIngredient>> = crate::store::read_json("web/ingredients.json").unwrap();
        let changed: HashSet<String> = old
            .iter()
            .filter_map(|(k, v)| v.as_ref().map(|j| (k, j)))
            .filter(|(k, j)| canonical(k) != **k || !same_ingredient(k, &j.name))
            .map(|(_, j)| j.id.clone())
            .collect();
        let dir = crate::store::path("web/recipes");
        let docs: Vec<Value> = std::fs::read_dir(dir).unwrap().flatten()
            .filter_map(|e| crate::catalog::read_doc(e.file_name().to_string_lossy().trim_end_matches(".json.gz")))
            .collect();
        let hit = docs.iter().filter(|d| d["constituents"].as_array().unwrap().iter()
            .any(|c| c["ingredient"]["id"].as_str().is_some_and(|id| changed.contains(id)))).count();
        println!("{} ingrédients Jow concernés, {hit} recettes sur {}", changed.len(), docs.len());
    }
}

#[cfg(test)]
mod refresh_real {
    /// Mise à jour des ingrédients sur 20 recettes importées (rien n'est enregistré dans les recettes).
    #[test]
    #[ignore]
    fn refresh_real() {
        let mut ids: Vec<String> = std::fs::read_dir(crate::store::path("web/recipes")).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().trim_end_matches(".json.gz").to_string())
            .filter(|id| id != "web-95431").take(19).collect();
        ids.insert(0, "web-95431".into());
        let (tx, rx) = std::sync::mpsc::channel();
        let start = std::time::Instant::now();
        super::refresh_imported(ids, crate::llm::Settings::load().model, tx);
        let mut n = 0;
        for p in rx.iter() {
            match p {
                super::Progress::Found(d) => {
                    n += 1;
                    if d["id"] == "web-95431" {
                        let names: Vec<&str> = d["constituents"].as_array().unwrap().iter().filter_map(|c| c["ingredient"]["name"].as_str()).collect();
                        println!("{} : {names:?} ; titre gardé : {}", d["id"], d["title"]);
                    }
                }
                super::Progress::Done(r) => { r.unwrap(); break }
                _ => {}
            }
        }
        println!("{n} recettes relues en {:.0} s", start.elapsed().as_secs_f64());
    }
}


#[cfg(test)]
mod audit_real {
    use super::*;

    /// Rapport de toutes les traductions d'ingrédients des recettes importées (hors réseau si les
    /// fiches sont enregistrées) : `cargo test audit_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn audit_real() {
        let mut matcher = Matcher::new(crate::llm::Settings::load().model);
        let out = std::env::var("AUDIT").unwrap();
        let docs: Vec<Value> = std::fs::read_dir(crate::store::path("web/recipes")).unwrap().flatten()
            .filter_map(|e| crate::catalog::read_doc(e.file_name().to_string_lossy().trim_end_matches(".json.gz")))
            .collect();
        let names: Vec<String> = docs.iter().flat_map(|d| ingredient_lines(&d["source"])).map(|l| parse_line(&l).name).collect();
        let start = std::time::Instant::now();
        matcher.prefetch(&names).unwrap();
        matcher.save();
        println!("ingrédients cherchés en {:.0} s", start.elapsed().as_secs_f64());
        let mut rows = vec!["id\ttitre\tligne\tportions\tjow\tquantite_totale\tunite\ttype".to_string()];
        for e in std::fs::read_dir(crate::store::path("web/recipes")).unwrap().flatten() {
            let id = e.file_name().to_string_lossy().trim_end_matches(".json.gz").to_string();
            let mut prev = crate::catalog::read_doc(&id).unwrap();
            // RERATE : redemande au modèle son avis sur le régime (titre et envies gardés).
            if let (Ok(_), Some(model)) = (std::env::var("RERATE"), crate::llm::Settings::load().model) {
                let lines = ingredient_lines(&prev["source"]);
                let directions = steps(&prev["source"]["recipeInstructions"]);
                if let Some(r) = crate::enrich::rate(&model, prev["title"].as_str().unwrap_or_default(), &lines, &directions).unwrap() {
                    prev["modelDiets"] = json!(r.diets);
                }
            }
            let Some(doc) = to_jow(prev["url"].as_str().unwrap(), &prev["source"], &mut matcher, Some(&prev)).unwrap() else {
                rows.push(format!("{id}\t{}\t(recette écartée)\t\t\t\t\t", prev["title"]));
                continue;
            };
            if std::env::var("APPLY").is_ok() {
                crate::catalog::add_web(&doc).unwrap();
            }
            let covers = as_number(&doc["source"]["recipeYield"]).filter(|y| *y >= 1.0).unwrap_or(4.0);
            for (kind, key) in [("panier", "constituents"), ("placard", "additionalConstituents")] {
                for c in doc[key].as_array().unwrap() {
                    let kind = if c["userText"].is_string() { "texte libre" } else { kind };
                    rows.push(format!("{id}\t{}\t{}\t{covers}\t{}\t{}\t{}\t{kind}",
                        doc["title"].as_str().unwrap(), c["line"].as_str().unwrap_or("?"),
                        c["ingredient"]["name"].as_str().unwrap_or("?"),
                        (c["quantityPerCover"].as_f64().unwrap_or(0.0) * covers * 1000.0).round() / 1000.0,
                        c["unit"]["name"].as_str().unwrap_or("?")));
                }
            }
        }
        matcher.save();
        std::fs::write(&out, rows.join("\n")).unwrap();
        println!("{} lignes écrites dans {out}", rows.len() - 1);
    }
}

#[cfg(test)]
mod bodies_real {
    /// Corps d'envoi de toutes les recettes importées, vérifiés sans rien envoyer.
    #[test]
    #[ignore]
    fn bodies_real() {
        let mut issues = std::collections::BTreeMap::<String, Vec<String>>::new();
        for e in std::fs::read_dir(crate::store::path("web/recipes")).unwrap().flatten() {
            let id = e.file_name().to_string_lossy().trim_end_matches(".json.gz").to_string();
            let doc = crate::catalog::read_doc(&id).unwrap();
            let body = super::upload_body(&doc, 2);
            let mut add = |k: &str| issues.entry(k.to_string()).or_default().push(doc["title"].as_str().unwrap().to_string());
            for c in body["constituents"].as_array().unwrap() {
                if c["quantityPerCover"].as_f64().unwrap_or(0.0) <= 0.0 { add("quantité nulle"); }
                if !c["unit"].is_string() { add("unité absente"); }
                if !c["ingredient"].is_string() { add("ingrédient absent"); }
            }
            if body["constituents"].as_array().unwrap().len() < 2 { add("moins de 2 ingrédients"); }
            if body["preparationTime"].is_null() || body["cookingTime"].is_null() { add("temps absent"); }
            if body["preparationTime"].as_f64() == Some(0.0) { add("temps de préparation nul"); }
            if body["directions"].as_array().unwrap().iter().any(|d| d["label"].as_str().unwrap_or("").trim().is_empty()) { add("étape vide"); }
            if body["title"].as_str().unwrap().chars().count() > 50 { add("titre trop long"); }
        }
        for (k, v) in &issues { println!("{k} : {} recettes, ex. {:?}", v.len(), &v[..v.len().min(3)]); }
    }
}

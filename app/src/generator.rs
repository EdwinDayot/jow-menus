//! Choix des recettes : filtre « vrai repas », critères, tirage varié, liste de courses.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::Datelike;
use rand::Rng;
use rand::distributions::{Distribution, WeightedIndex};
use serde::{Deserialize, Serialize};

use crate::catalog::Recipe;

pub const DIETS: [(&str, &str); 6] = [
    ("vegetarian", "Végétarien"),
    ("vegan", "Vegan"),
    ("porkless", "Sans porc"),
    ("pescatarian", "Pescétarien"),
    ("glutenFree", "Sans gluten"),
    ("dairyFree", "Sans lactose"),
];
/// Envies : clés calculées par `catalog::tags`.
pub const TAGS: [(&str, &str); 8] = [
    ("balanced", "Équilibré"),
    ("protein", "Riche en protéines"),
    ("veggies", "Riche en légumes"),
    ("easy", "Facile"),
    ("onepan", "Peu de vaisselle"),
    ("comfort", "Réconfortant"),
    ("kids", "Pour les enfants"),
    ("lowcarbon", "Faible impact carbone"),
];
/// Activité physique : fixe le minimum de calories et de protéines d'un plat principal
/// (environ un tiers des besoins de la journée).
#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Activity {
    #[default]
    Low,
    Moderate,
    Active,
    Intense,
}

impl Activity {
    pub const ALL: [Activity; 4] = [Self::Low, Self::Moderate, Self::Active, Self::Intense];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Peu ou pas de sport",
            Self::Moderate => "1 à 2 séances par semaine",
            Self::Active => "3 à 4 séances par semaine",
            Self::Intense => "5 séances ou plus",
        }
    }

    /// (kcal, g de protéines) minimum par portion.
    pub fn minimums(self) -> (f64, f64) {
        match self {
            Self::Low => (400.0, 20.0),
            Self::Moderate => (450.0, 25.0),
            Self::Active => (550.0, 30.0),
            Self::Intense => (600.0, 35.0),
        }
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Criteria {
    pub meals: usize,
    pub people: u32,
    pub diets: Vec<String>,
    /// Clés de `TAGS` que chaque recette doit toutes remplir.
    pub tags: Vec<String>,
    /// 0 : pas de limite.
    pub max_time: u32,
    /// En euros par portion, 0 : pas de limite.
    pub max_price: f32,
    /// Note minimum sur 5, 0 : pas de limite (les recettes sans avis sont alors écartées).
    pub min_rating: f32,
    pub activity: Activity,
    /// Ingrédients à éviter, séparés par des virgules.
    pub avoid: String,
    pub seasonal: bool,
    pub use_tools: bool,
    /// Écarter les ingrédients exclus du profil Jow.
    pub use_tastes: bool,
    /// Ne garder que le quart des recettes compatibles au meilleur score bayésien.
    pub top_rated: bool,
    pub fresh_weeks: usize,
}

impl Default for Criteria {
    fn default() -> Self {
        Self {
            meals: 5,
            people: 2,
            diets: vec![],
            tags: vec![],
            max_time: 0,
            max_price: 0.0,
            min_rating: 0.0,
            activity: Activity::Low,
            avoid: String::new(),
            seasonal: true,
            use_tools: true,
            use_tastes: true,
            top_rated: false,
            fresh_weeks: 3,
        }
    }
}

/// Un vrai repas : plat principal, assez de calories et de protéines pour l'activité, pas un petit-déjeuner.
fn is_real_meal(r: &Recipe, c: &Criteria) -> bool {
    let title = r.title.to_lowercase();
    let (min_kcal, min_protein) = c.activity.minimums();
    r.is_main_course
        && !r.archived
        && r.kcal >= min_kcal
        && r.protein >= min_protein
        && !title.contains("breakfast")
        && !title.contains("brunch")
}

/// Indices des recettes du catalogue qui respectent les critères.
pub fn eligible(
    catalog: &[Recipe],
    c: &Criteria,
    owned_tools: Option<&HashSet<String>>,
    excluded_tastes: Option<&HashSet<String>>,
    excluded: &HashSet<String>,
) -> Vec<usize> {
    let month = MONTHS[chrono::Local::now().month0() as usize];
    let avoid: Vec<String> = c
        .avoid
        .split(',')
        .map(|w| w.trim().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let mut pool: Vec<usize> = catalog
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            is_real_meal(r, c)
                && !excluded.contains(&r.id)
                && c.diets
                    .iter()
                    .all(|d| r.habits.get(d).copied().unwrap_or(false))
                && c.tags.iter().all(|t| r.tags.contains(t))
                && owned_tools
                    .is_none_or(|owned| r.non_trivial_tool_ids.iter().all(|t| owned.contains(t)))
                && excluded_tastes.is_none_or(|ex| !r.taste_ids.iter().any(|t| ex.contains(t)))
                && (c.max_time == 0 || r.total_time <= c.max_time)
                && (c.max_price <= 0.0 || r.price_cents as f32 <= c.max_price * 100.0)
                && (c.min_rating <= 0.0
                    || r.rating_count > 0 && r.stars() + 1e-6 >= c.min_rating as f64)
                && (!c.seasonal || r.seasonality.get(month).copied().unwrap_or(true))
                && {
                    let haystack = format!("{} {}", r.composition, r.title).to_lowercase();
                    !avoid.iter().any(|w| haystack.contains(w))
                }
        })
        .map(|(i, _)| i)
        .collect();
    pool = one_per_title(catalog, pool);
    if c.top_rated {
        pool = top_quarter(catalog, pool);
    }
    pool
}

/// Une seule version par plat (Jow publie des variantes au même titre, pour Cookeo, Thermomix…) :
/// la plus notée, dans l'ordre du catalogue.
fn one_per_title(catalog: &[Recipe], pool: Vec<usize>) -> Vec<usize> {
    let mut best: HashMap<&str, usize> = HashMap::new();
    for &i in &pool {
        let slot = best.entry(catalog[i].title.as_str()).or_insert(i);
        if catalog[i].rating_count > catalog[*slot].rating_count {
            *slot = i;
        }
    }
    pool.into_iter()
        .filter(|&i| best[catalog[i].title.as_str()] == i)
        .collect()
}

/// Note « crédible » : chaque note est rapprochée de la moyenne du catalogue d'autant plus
/// qu'elle a peu d'avis (moyenne bayésienne). Une recette sans avis vaut la moyenne.
pub struct RatingPrior {
    mean: f64,
    weight: f64,
}

impl RatingPrior {
    /// Moyenne des notes et nombre d'avis médian des recettes notées.
    pub fn of(catalog: &[Recipe]) -> Self {
        let mut counts: Vec<u32> = catalog
            .iter()
            .filter(|r| r.rating_count > 0)
            .map(|r| r.rating_count)
            .collect();
        if counts.is_empty() {
            return Self {
                mean: 0.5,
                weight: 1.0,
            };
        }
        counts.sort_unstable();
        let rated = catalog.iter().filter(|r| r.rating_count > 0);
        let mean = rated.clone().map(|r| r.rating).sum::<f64>() / counts.len() as f64;
        Self {
            mean,
            weight: counts[counts.len() / 2].max(1) as f64,
        }
    }

    pub fn score(&self, r: &Recipe) -> f64 {
        let n = r.rating_count as f64;
        (n * r.rating + self.weight * self.mean) / (n + self.weight)
    }
}

/// Le quart supérieur (au moins une recette) selon la note crédible.
fn top_quarter(catalog: &[Recipe], mut pool: Vec<usize>) -> Vec<usize> {
    let prior = RatingPrior::of(catalog);
    pool.sort_by(|&a, &b| {
        prior
            .score(&catalog[b])
            .total_cmp(&prior.score(&catalog[a]))
    });
    pool.truncate(pool.len().div_ceil(4));
    pool
}

/// Tirage pondéré par la note (les recettes bien notées sortent plus souvent).
fn weighted(catalog: &[Recipe], candidates: &[usize], rng: &mut impl Rng) -> usize {
    // Pondéré par la note crédible : une 5,0 à 10 avis pèse moins qu'une 4,8 à 500 avis.
    let prior = RatingPrior::of(catalog);
    let weights = candidates
        .iter()
        .map(|&i| prior.score(&catalog[i]).max(0.05).powi(3));
    WeightedIndex::new(weights)
        .map(|d| d.sample(rng))
        .unwrap_or(0)
}

/// Choisit `n` recettes variées (le pool n'a qu'une version par titre) : une famille de plat une
/// seule fois tant que le choix le permet, puis les recettes mises de côté pour compléter.
pub fn pick(catalog: &[Recipe], pool: &[usize], n: usize, rng: &mut impl Rng) -> Vec<usize> {
    let mut remaining = pool.to_vec();
    let (mut chosen, mut families, mut same_family) = (Vec::new(), HashSet::new(), Vec::new());
    while !remaining.is_empty() && chosen.len() < n {
        let idx = remaining.swap_remove(weighted(catalog, &remaining, rng));
        if families.insert(catalog[idx].family.as_str()) {
            chosen.push(idx);
        } else {
            same_family.push(idx);
        }
    }
    let missing = n - chosen.len();
    chosen.extend(same_family.into_iter().take(missing));
    chosen
}

/// Remplaçant pour la recette en position `slot`, d'une famille absente du reste du menu si possible.
pub fn replacement(
    catalog: &[Recipe],
    pool: &[usize],
    menu: &[usize],
    slot: usize,
    rng: &mut impl Rng,
) -> Option<usize> {
    let families: HashSet<&str> = menu
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != slot)
        .map(|(_, &r)| catalog[r].family.as_str())
        .collect();
    let titles: HashSet<&str> = menu.iter().map(|&r| catalog[r].title.as_str()).collect();
    let candidates: Vec<usize> = pool
        .iter()
        .copied()
        .filter(|&i| !titles.contains(catalog[i].title.as_str()))
        .collect();
    let fresh: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&i| !families.contains(catalog[i].family.as_str()))
        .collect();
    let from = if fresh.is_empty() { candidates } else { fresh };
    (!from.is_empty()).then(|| from[weighted(catalog, &from, rng)])
}

#[derive(Clone, Serialize)]
pub struct Item {
    pub name: String,
    pub unit: String,
    pub quantity: f64,
    pub recipes: Vec<String>,
    pub image_url: String,
}

impl Item {
    pub fn display_quantity(&self) -> String {
        format_quantity(self.quantity, &self.unit)
    }
}

/// Quantité lisible : « 200 g », « 6 cl », « 1,5 », « 2 cuillère à soupe ».
pub fn format_quantity(q: f64, unit: &str) -> String {
    let num = |x: f64| {
        let s = format!("{x:.2}");
        s.trim_end_matches('0')
            .trim_end_matches('.')
            .replace('.', ",")
    };
    match unit {
        "Kilogramme" if q < 1.0 => format!("{} g", (q * 1000.0).round()),
        "Kilogramme" => format!("{} kg", num(q)),
        "Litre" if q < 1.0 => format!("{} cl", (q * 100.0).round()),
        "Litre" => format!("{} L", num(q)),
        "Pièce" | "" => num(q),
        unit => format!("{} {}", num(q), unit.to_lowercase()),
    }
}

/// Ingrédients du menu additionnés pour le nombre de personnes.
pub fn shopping_list(catalog: &[Recipe], menu: &[usize], people: u32) -> Vec<Item> {
    let mut items: BTreeMap<(String, String), Item> = BTreeMap::new();
    for &i in menu {
        let r = &catalog[i];
        let covers = people.max(r.min_covers) as f64;
        for ing in r.ingredients.iter().filter(|i| !i.optional) {
            let item = items
                .entry((ing.name.to_lowercase(), ing.unit.clone()))
                .or_insert_with(|| Item {
                    name: ing.name.clone(),
                    unit: ing.unit.clone(),
                    quantity: 0.0,
                    image_url: ing.image_url.clone(),
                    recipes: vec![],
                });
            item.quantity += ing.qty_per_cover * covers;
            if !item.recipes.contains(&r.title) {
                item.recipes.push(r.title.clone());
            }
        }
    }
    items.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rated(rating: f64, count: u32) -> Recipe {
        let mut r: Recipe = serde_json::from_value(serde_json::json!({
            "id": "x", "title": "x", "url": "", "family": "", "is_main_course": true, "archived": false,
            "kcal": 500.0, "protein": 30.0, "nutriscore": "", "total_time": 20, "price_cents": 300,
            "rating": 0.0, "rating_count": 0, "min_covers": 1, "habits": {}, "seasonality": {},
            "composition": "", "ingredients": [], "tools": [], "non_trivial_tool_ids": [],
            "taste_ids": [], "image_url": ""
        }))
        .unwrap();
        r.rating = rating;
        r.rating_count = count;
        r
    }

    #[test]
    fn many_reviews_beat_few_perfect_ones() {
        // Catalogue type : moyenne 4,4/5, 100 avis médians.
        let mut catalog: Vec<Recipe> = (0..50).map(|_| rated(0.88, 100)).collect();
        catalog.push(rated(1.0, 10)); // 5,0 avec 10 avis
        catalog.push(rated(0.96, 500)); // 4,8 avec 500 avis
        let prior = RatingPrior::of(&catalog);
        let few = prior.score(&catalog[50]);
        let many = prior.score(&catalog[51]);
        assert!(
            many > few,
            "4,8 à 500 avis ({many}) doit passer devant 5,0 à 10 avis ({few})"
        );
        let top = top_quarter(&catalog, (0..catalog.len()).collect());
        assert_eq!(top[0], 51);
    }
    use rand::SeedableRng;

    #[test]
    fn pick_fills_menu_even_with_repeated_families() {
        // 5 recettes, familles A A B B C, 5 repas demandés : tout doit sortir.
        let catalog: Vec<Recipe> = ["A", "A", "B", "B", "C"]
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let mut r = rated(0.9, 100);
                r.title = format!("plat {i}");
                r.family = f.to_string();
                r
            })
            .collect();
        for seed in 0..50 {
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            let menu = pick(&catalog, &[0, 1, 2, 3, 4], 5, &mut rng);
            assert_eq!(menu.len(), 5, "graine {seed}");
            let distinct: HashSet<&str> = menu[..3].iter().map(|&i| catalog[i].family.as_str()).collect();
            assert_eq!(distinct.len(), 3, "familles différentes d'abord");
        }
    }

    #[test]
    fn eligible_keeps_one_version_per_title() {
        let mut catalog = vec![rated(0.9, 10), rated(0.9, 300), rated(0.9, 50)];
        catalog[2].title = "autre".into();
        let pool = eligible(&catalog, &Criteria { seasonal: false, ..Criteria::default() }, None, None, &HashSet::new());
        assert_eq!(pool, vec![1, 2]);
    }

    /// Sur les vraies données de l'app : `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn smoke_real_catalog() {
        let catalog = crate::catalog::build().expect("build");
        let c = Criteria::default();
        let profile: crate::jow::Profile =
            crate::store::read_json("jow_profile.json").unwrap_or_default();
        let owned: HashSet<String> = profile.tools.iter().map(|t| t.id.clone()).collect();
        let tastes: HashSet<String> = profile
            .excluded_tastes
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let pool = eligible(&catalog, &c, Some(&owned), Some(&tastes), &HashSet::new());
        let all = eligible(&catalog, &c, None, None, &HashSet::new());
        for &i in &pool {
            let r = &catalog[i];
            assert!(
                !r.taste_ids.iter().any(|t| tastes.contains(t)),
                "ingrédient exclu dans {}",
                r.title
            );
        }
        println!(
            "{} recettes, {} éligibles ({} sans filtre équipements ni goûts)",
            catalog.len(),
            pool.len(),
            all.len()
        );
        let excluded_by_tools: Vec<&str> = all
            .iter()
            .filter(|i| !pool.contains(i))
            .take(5)
            .map(|&i| catalog[i].title.as_str())
            .collect();
        println!("écartées (équipement ou goût) : {excluded_by_tools:?}");
        let rated = Criteria {
            min_rating: 4.5,
            ..Criteria::default()
        };
        let good = eligible(&catalog, &rated, None, None, &HashSet::new());
        assert!(
            good.iter()
                .all(|&i| catalog[i].rating_count > 0 && catalog[i].stars() >= 4.5)
        );
        println!("note ≥ 4,5 : {} recettes sur {}", good.len(), all.len());
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let mut menu = pick(&catalog, &pool, 5, &mut rng);
        assert_eq!(menu.len(), 5);
        for &i in &menu {
            let r = &catalog[i];
            assert!(r.is_main_course && r.kcal >= 400.0 && r.protein >= 20.0);
            println!(
                "- {} [{}] {} kcal, outils {:?}",
                r.title, r.family, r.kcal, r.tools
            );
        }
        let families: HashSet<&str> = menu.iter().map(|&i| catalog[i].family.as_str()).collect();
        assert_eq!(families.len(), 5, "familles variées");
        let old = menu[0];
        menu[0] = replacement(&catalog, &pool, &menu, 0, &mut rng).expect("remplaçant");
        assert_ne!(menu[0], old);
        let items = shopping_list(&catalog, &menu, 2);
        assert!(!items.is_empty());
        for it in items.iter().take(6) {
            println!("  {} : {}", it.name, it.display_quantity());
        }
    }
}

#[cfg(test)]
mod real_data {
    use super::*;

    /// Classement bayésien sur les vraies données : `cargo test top_rated_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn top_rated_real() {
        let catalog = crate::catalog::load();
        let prior = RatingPrior::of(&catalog);
        println!(
            "moyenne {:.2}/5, poids {} avis",
            prior.mean * 5.0,
            prior.weight
        );
        let all = eligible(&catalog, &Criteria::default(), None, None, &HashSet::new());
        let top = eligible(
            &catalog,
            &Criteria {
                top_rated: true,
                ..Criteria::default()
            },
            None,
            None,
            &HashSet::new(),
        );
        println!(
            "{} recettes compatibles, {} parmi les mieux notées",
            all.len(),
            top.len()
        );
        for &i in top.iter().take(5) {
            let r = &catalog[i];
            println!(
                "  {:.2} crédible · {:.1}/5 ({} avis) · {}",
                prior.score(r) * 5.0,
                r.stars(),
                r.rating_count,
                r.title
            );
        }
        let perfect_few = all
            .iter()
            .find(|&&i| catalog[i].stars() >= 5.0 && catalog[i].rating_count < 30);
        if let Some(&i) = perfect_few {
            let r = &catalog[i];
            println!(
                "exemple 5,0 peu noté : {} ({} avis) → {:.2} crédible, retenue : {}",
                r.title,
                r.rating_count,
                prior.score(r) * 5.0,
                top.contains(&i)
            );
        }
    }
}

#[cfg(test)]
mod tags_real {
    use super::*;

    /// Recettes gardées par chaque envie : `cargo test tags_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tags_real() {
        let catalog = crate::catalog::build().expect("build");
        let none = HashSet::new();
        let all = eligible(&catalog, &Criteria::default(), None, None, &none).len();
        for activity in Activity::ALL {
            let c = Criteria {
                activity,
                ..Criteria::default()
            };
            let n = eligible(&catalog, &c, None, None, &none).len();
            assert!(n > 0, "{} ne garde aucune recette", activity.label());
            println!("{} : {n}", activity.label());
        }
        for (key, label) in TAGS {
            let c = Criteria {
                tags: vec![key.to_string()],
                ..Criteria::default()
            };
            let n = eligible(&catalog, &c, None, None, &none).len();
            assert!(n > 0, "{label} ne garde aucune recette");
            println!("{label} : {n} / {all}");
        }
    }
}

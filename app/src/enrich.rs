//! Ce que le modèle local déduit d'une recette importée, qui n'a pas les données de Jow :
//! son régime (lu dans les lignes d'ingrédients telles qu'écrites sur le site) et ses envies.

use std::collections::HashMap;

use serde_json::json;

/// (clé d'envie, consigne de notation de 0 à 10, seuil retenu).
const RATED: [(&str, &str, u64); 7] = [
    ("balanced", "repas équilibré (10 = légumes, protéines maigres, féculents complets ; 0 = friture, beaucoup de fromage, de crème ou de sucre)", 8),
    ("veggies", "part de légumes (10 = surtout des légumes ; 0 = aucun légume)", 8),
    ("easy", "facilité (10 = rien de technique, peu d'étapes ; 0 = technique, beaucoup d'étapes)", 7),
    ("onepan", "vaisselle (10 = tout cuit dans un seul récipient ; 0 = plusieurs casseroles, plats et ustensiles)", 8),
    ("comfort", "plat réconfortant d'hiver (10 = gratin, raclette, plat mijoté, pâtes crémeuses ; 0 = salade, poke bowl, plat léger ou froid)", 8),
    ("kids", "un enfant de 6 ans le mangerait volontiers (10 = pâtes, gratin, nuggets, croque ; 0 = plat épicé, amer, poisson cru, abats)", 7),
    ("lowcarbon", "faible impact carbone (10 = végétal et de saison ; 0 = bœuf, agneau, produits importés par avion)", 7),
];
/// Régimes (clés Jow) et leur définition pour le modèle.
const DIETS: [(&str, &str); 6] = [
    ("vegetarian", "végétarien : ni viande, ni poisson, ni fruits de mer, ni bouillon ou gélatine animale"),
    ("vegan", "vegan : aucun produit animal (ni lait, beurre, fromage, œuf, miel)"),
    ("pescatarian", "pescétarien : pas de viande (poisson et fruits de mer permis)"),
    ("porkless", "sans porc : ni porc, jambon, lardons, chorizo, saucisson, bacon"),
    ("glutenFree", "sans gluten : ni blé, pâtes, pain, farine, semoule, chapelure, sauce soja classique"),
    ("dairyFree", "sans lactose : ni lait, beurre, crème, fromage, yaourt"),
];

pub struct Rating {
    /// Titre descriptif proposé (les titres des sites sont parfois trompeurs).
    pub title: Option<String>,
    pub envies: Vec<String>,
    pub diets: HashMap<String, bool>,
}

/// Produit Jow qui correspond exactement à une ligne de recette, parmi `options` (résultats de
/// la recherche Jow) ; `None` si aucun ne convient.
pub fn choose_ingredient(model: &str, line: &str, options: &[String]) -> Result<Option<usize>, String> {
    let prompt = format!(
        "Ligne d'une recette : « {line} ».\nProduits du supermarché :\n{}\n\n\
         Quel produit correspond exactement à l'ingrédient de la ligne : même produit, même \
         variante, même préparation ? Un produit fumé, pané, à la tomate, végétal, protéiné, \
         sans gluten, en tranches, de charcuterie ou déjà cuisiné ne convient que si la ligne le \
         dit. Si la ligne ne précise pas, choisis la version la plus courante et la plus neutre \
         (nature, crue ou à cuire ; légumes pour un bouillon). Réponds -1 si aucun ne convient.",
        options.iter().enumerate().map(|(i, o)| format!("{i}. {o}")).collect::<Vec<_>>().join("\n")
    );
    let schema = json!({
        "type": "object",
        "properties": {"choix": {"type": "integer", "minimum": -1, "maximum": options.len() as i64 - 1}},
        "required": ["choix"],
    });
    let answer = crate::llm::chat_json(model, &prompt, &schema)?;
    Ok(answer
        .and_then(|a| a["choix"].as_i64())
        .filter(|c| *c >= 0 && (*c as usize) < options.len())
        .map(|c| c as usize))
}

/// Régime et envies d'une recette d'après son titre, ses lignes d'ingrédients et ses étapes.
pub fn rate(model: &str, title: &str, lines: &[String], steps: &[String]) -> Result<Option<Rating>, String> {
    let prompt = format!(
        "Recette : « {title} ».\nIngrédients :\n{}\nÉtapes :\n{}\n\n\
         Régimes : réponds vrai seulement si la recette respecte entièrement le régime, avec les \
         conventions des applis de recettes : les fromages (parmesan compris), les œufs, le beurre \
         et le miel sont végétariens ; un bouillon sans précision est un bouillon de légumes.\n{}\n\n\
         Envies : donne une note de 0 à 10 pour chaque critère, en utilisant toute l'échelle.\n{}\n\n\
         titre : un titre clair qui décrit le plat, à la manière de Jow : le plat et ses \
         ingrédients principaux, 50 caractères au plus, sans superlatif ni nom de personne \
         (exemples : « Curry de pois chiches & riz », « Gratin de courgettes au chèvre »).",
        lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"),
        steps.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n"),
        DIETS.iter().map(|(k, d)| format!("- {k} : {d}")).collect::<Vec<_>>().join("\n"),
        RATED.iter().map(|(k, d, _)| format!("- {k} : {d}")).collect::<Vec<_>>().join("\n"),
    );
    let mut properties = serde_json::Map::new();
    for (k, _) in DIETS {
        properties.insert(k.into(), json!({"type": "boolean"}));
    }
    for (k, _, _) in RATED {
        properties.insert(k.into(), json!({"type": "integer", "minimum": 0, "maximum": 10}));
    }
    properties.insert("titre".into(), json!({"type": "string"}));
    let required: Vec<&str> = DIETS.iter().map(|d| d.0).chain(RATED.iter().map(|r| r.0)).chain(["titre"]).collect();
    let schema = json!({"type": "object", "properties": properties, "required": required});
    let Some(answer) = crate::llm::chat_json(model, &prompt, &schema)? else {
        return Ok(None);
    };
    let title = answer["titre"].as_str().map(str::trim).filter(|t| (3..=60).contains(&t.chars().count()));
    Ok(Some(Rating {
        title: title.map(String::from),
        envies: RATED
            .iter()
            .filter(|(k, _, min)| answer[*k].as_u64().is_some_and(|n| n >= *min))
            .map(|(k, _, _)| k.to_string())
            .collect(),
        diets: DIETS
            .iter()
            .map(|(k, _)| (k.to_string(), answer[*k].as_bool() == Some(true)))
            .collect(),
    }))
}

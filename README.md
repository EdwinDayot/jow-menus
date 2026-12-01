# Jow Menus

App macOS en pur Rust (egui) qui génère des menus Jow composés de **vrais repas** et les
envoie dans l'app Jow, qui remplit ensuite le panier E.Leclerc Drive.

## Installer / mettre à jour l'app

    app/bundle.sh        # compile et installe ~/Applications/Jow Menus.app

(Rust via Homebrew : `export PATH=/opt/homebrew/opt/rustup/bin:$PATH`)

## Utilisation

1. **Mettre à jour le catalogue** : télécharge les recettes Jow manquantes (~30 min la
   première fois, rythme volontairement lent, reprend s'il est interrompu).
2. **Connecter Jow** (une fois) : colle le `refreshToken` de jow.fr (instructions dans l'app).
3. **Équipements → Synchroniser depuis Jow** : récupère ceux de ton profil.
4. Règle les critères, **Générer le menu**, remplace les plats qui ne te plaisent pas.
5. **Envoyer à Jow** : scanne le QR code avec l'iPhone, ajoute les recettes à ton menu dans
   l'app Jow et lance les courses.

« Vrai repas » = plat principal Jow, pas de petit-déjeuner, avec un minimum de calories et
de protéines par portion selon l'activité physique choisie (de 400 kcal / 20 g à 600 kcal / 35 g). Menu varié (une famille de plat une fois), recettes de saison, pas de recette
des 3 derniers menus envoyés, et seulement des recettes faisables avec tes équipements.

## Recettes du web

Quand moins de 40 recettes correspondent aux critères, l'app **cherche seule sur Marmiton**
(ingrédients variés : protéines compatibles avec le régime, légumes, céréales ; 12 par
recherche, les moins explorés d'abord, page suivante à chaque fois, ~1 page par seconde,
5 recherches au plus par session) et ajoute tous les plats lus qui ne sont pas déjà au catalogue, même ceux
qui ne respectent pas les critères du moment (ils serviront s'ils changent) (même titre, ou au moins 80 % d'ingrédients en commun). Chaque ingrédient est traduit
en ingrédient Jow (régime, ingrédients exclus, liste de courses). Une recette ajoutée est créée
en privé dans ton compte Jow seulement quand un menu envoyé la contient. Réglages et bouton
« Chercher maintenant » : *Recettes du web*.

## Modèle local

Un modèle Ollama (rien ne sort du Mac), géré depuis *Recettes du web → Gérer le modèle…*
(installation, démarrage, téléchargement, suppression, choix) :
- traduit les quantités que Jow ne lit pas (« 1 bloc de tofu » → 200 g) ; les réponses
  absurdes (plus de 5 kg, 5 L ou 20 unités pour une ligne) sont écartées ;
- complète les **recettes importées**, qui n'ont pas les données de Jow : il lit le titre, les
  lignes d'ingrédients et les étapes, et en déduit le régime (combiné à celui des ingrédients
  Jow : une recette n'est végétarienne que si les deux le disent) et les envies (« Riche en
  protéines » : au moins 30 g par portion ; « Équilibré » : jamais au-delà de 900 kcal). Sans
  modèle, une ligne sans équivalent Jow rend la recette incompatible avec les régimes.
- renomme les recettes importées avec un titre descriptif façon Jow (« Curry de pois chiches &
  riz ») ; le titre du site reste affiché dans la fiche.

Le régime vient du profil Jow, synchronisé à chaque ouverture de l'app : ses indications
végétarien, sans porc… sont fiables (aucune viande ni poisson dans les 1 131 plats végétariens).

## Données

`~/Library/Application Support/Jow Menus/` : recettes complètes (`full/*.json.gz`), catalogue
(`catalog.json`), recettes importées (`web/`), critères, équipements, historique des menus (`menus/`) et jeton Jow
(`jow_token`, ne le partage pas).

Test sur les vraies données : `cd app && cargo test --release -- --ignored --nocapture`

⚠️ API Jow non officielle : elle peut changer sans prévenir.

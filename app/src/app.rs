//! Interface egui : critères, menu, liste de courses, envoi à Jow.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Margin, Rect, RichText, Sense, Shadow, Stroke,
    StrokeKind, UiBuilder, Vec2, load::TexturePoll, pos2,
};
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::catalog::{self, Details, Progress, Recipe};
use crate::generator::{self, Activity, Criteria, DIETS, TAGS};
use crate::jow::{Client, GOALS, Profile};
use crate::preview::Preview;
use crate::store;
use crate::theme::{self, Palette, R_CARD, R_CONTROL, Step};
use crate::llm;
use crate::web;

const CARD_MIN_WIDTH: f32 = 280.0;
const CARD_HEIGHT: f32 = 440.0;
const CARD_IMAGE: f32 = 190.0;
const GAP: f32 = 16.0;
const PAGE_MARGIN: i8 = 28;
/// En dessous de ce nombre de recettes compatibles, l'app cherche sur Marmiton.
const WEB_TARGET: usize = 40;
/// Recherches automatiques au plus par session (une page de chaque mot-clé à chaque fois).
const MAX_WEB_RUNS: usize = 5;

#[derive(Default)]
struct WebTally {
    read: usize,
    compatible: usize,
    duplicates: usize,
    added: usize,
    /// Recettes déjà importées, relues et mises à jour (meilleure lecture des ingrédients…).
    updated: usize,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Menu,
    Shopping,
}

enum JowReply {
    Token(Result<(), String>),
    Profile(Result<Profile, String>),
    Shared(Result<String, String>),
}

struct Task<T> {
    rx: Receiver<T>,
    label: String,
}

struct Share {
    link: String,
    qr: Option<qrcode::QrCode>,
}

pub struct App {
    catalog: Vec<Recipe>,
    criteria: Criteria,
    /// Équipements, régime et ingrédients exclus repris de Jow.
    profile: Option<Profile>,
    /// Recettes éligibles au moment de la génération (pour les remplacements).
    pool: Vec<usize>,
    /// Indices dans `catalog`.
    menu: Vec<usize>,
    tab: Tab,
    checked: HashSet<String>,
    rng: StdRng,
    catalog_task: Option<Task<Progress>>,
    catalog_step: Option<(usize, usize)>,
    jow_task: Option<Task<JowReply>>,
    share: Option<Share>,
    show_token: bool,
    token_input: String,
    show_tools: bool,
    notice: Option<(String, bool)>,
    /// Fiche recette ouverte : position dans le menu et contenu lu dans le cache.
    detail: Option<(usize, Option<Details>)>,
    /// Nombre de recettes compatibles avec les critères actuels, et l'état qui l'a produit.
    eligible_cache: Option<(String, usize)>,
    preview: Option<Preview>,
    show_web: bool,
    web: web::Settings,
    web_task: Option<Task<web::Progress>>,
    web_step: Option<(usize, usize)>,
    /// Bilan de la dernière recherche automatique.
    web_summary: Option<String>,
    /// Recherches lancées pendant cette session (plafonnées).
    web_runs: usize,
    /// Recherche en cours : plats lus, compatibles, déjà au catalogue, ajoutés.
    web_tally: WebTally,
    /// Critères pour lesquels une recherche n'a rien ajouté : on n'insiste pas.
    web_exhausted: HashSet<String>,
    /// Termes de recherche et s'il en reste un jamais lu (relu après chaque recherche).
    web_unexplored: Option<(String, bool)>,
    /// Arrête la recherche en cours (entre deux pages).
    web_stop: Option<Arc<AtomicBool>>,
    /// « Tout relire » demandé pendant une recherche : fait dès qu'elle s'est arrêtée.
    web_restart: bool,
    /// La tâche web en cours relit les ingrédients des recettes importées (pas une recherche).
    web_refreshing: bool,
    /// Recettes importées renommées par le modèle (une fois), au fil de l'eau.
    retitle: Option<Receiver<Recipe>>,

    show_llm: bool,
    llm: llm::Settings,
    /// État d'Ollama, connu après la première vérification.
    llm_status: Option<llm::Status>,
    llm_task: Option<Task<llm::Progress>>,
    llm_step: Option<(usize, usize)>,
    /// Modèle en cours de téléchargement : choisi à la fin si aucun ne l'est.
    llm_pulling: Option<String>,
}

impl App {
    pub fn new() -> Self {
        let mut app = Self {
            catalog: catalog::load(),
            criteria: store::read_json("settings.json").unwrap_or_default(),
            profile: store::read_json("jow_profile.json"),
            pool: vec![],
            menu: vec![],
            tab: Tab::Menu,
            checked: HashSet::new(),
            rng: StdRng::from_entropy(),
            catalog_task: None,
            catalog_step: None,
            jow_task: None,
            share: None,
            show_token: false,
            token_input: String::new(),
            show_tools: false,
            notice: None,
            detail: None,
            eligible_cache: None,
            preview: Preview::from_env(),
            show_web: false,
            web: web::Settings::load(),
            web_task: None,
            web_step: None,
            web_summary: None,
            web_runs: 0,
            web_tally: WebTally::default(),
            web_exhausted: HashSet::new(),
            web_unexplored: None,
            web_stop: None,
            web_restart: false,
            web_refreshing: false,
            retitle: None,

            show_llm: false,
            llm: llm::Settings::load(),
            llm_status: None,
            llm_task: None,
            llm_step: None,
            llm_pulling: None,
        };
        // Recettes déjà téléchargées mais catalogue absent : on le reconstruit (sans réseau).
        if app.catalog.is_empty() && catalog::has_cache() {
            app.refresh_catalog(false);
        }
        app.start_retitle();
        // Le profil Jow (régime, équipements, ingrédients exclus) peut avoir changé dans Jow.
        if app.preview.is_none() && store::has_token() {
            app.ask_jow("Synchronisation du profil Jow…", |c| JowReply::Profile(c.sync_profile()));
        }
        app.open_preview();
        app
    }

    fn open_preview(&mut self) {
        let Some(view) = self.preview.as_ref().map(|p| p.view.clone()) else {
            return;
        };
        if view == "empty" {
            return;
        }
        self.rng = StdRng::seed_from_u64(7);
        self.generate();
        match view.as_str() {
            "courses" => self.tab = Tab::Shopping,
            "recipe" => self.open_detail(0),
            "profile" => self.show_tools = true,
            "llm" => {
                self.show_llm = true;
                self.llm_job(llm::Job::Refresh);
            }
            "web" => self.show_web = true,
            "progress" => {
                let (_tx, rx) = channel();
                self.catalog_step = Some((1200, 2870));
                self.catalog_task = Some(Task {
                    rx,
                    label: "Téléchargement des recettes : 1200 / 2870".into(),
                });
            }
            "share" => {
                let link = "https://app.jow.com/apercu".to_string();
                self.share = Some(Share {
                    qr: qrcode::QrCode::new(link.as_bytes()).ok(),
                    link,
                });
            }
            _ => {}
        }
    }

    fn refresh_catalog(&mut self, download: bool) {
        let (tx, rx) = channel();
        thread::spawn(move || catalog::refresh(tx, download));
        self.catalog_step = None;
        self.catalog_task = Some(Task {
            rx,
            label: "Démarrage…".into(),
        });
    }

    fn ask_jow(&mut self, label: &str, job: impl FnOnce(Client) -> JowReply + Send + 'static) {
        let (tx, rx) = channel();
        thread::spawn(move || {
            let _ = tx.send(job(Client::new()));
        });
        self.jow_task = Some(Task {
            rx,
            label: label.into(),
        });
    }

    fn owned_tools(&self) -> Option<HashSet<String>> {
        let profile = self.profile.as_ref().filter(|_| self.criteria.use_tools)?;
        Some(profile.tools.iter().map(|t| t.id.clone()).collect())
    }

    fn excluded_tastes(&self) -> Option<HashSet<String>> {
        let profile = self.profile.as_ref().filter(|_| self.criteria.use_tastes)?;
        Some(
            profile
                .excluded_tastes
                .iter()
                .map(|t| t.id.clone())
                .collect(),
        )
    }

    /// Recettes compatibles avec les critères actuels, le profil Jow et l'historique.
    fn eligible_now(&self) -> Vec<usize> {
        let excluded = store::recent_ids(self.criteria.fresh_weeks);
        generator::eligible(
            &self.catalog,
            &self.criteria,
            self.owned_tools().as_ref(),
            self.excluded_tastes().as_ref(),
            &excluded,
        )
    }

    /// Nombre de recettes compatibles, recalculé seulement quand un critère, le profil ou le catalogue change.
    fn eligible_count(&mut self, ctx: &egui::Context) -> usize {
        let key = self.criteria_key();
        if let Some((_, count)) = self
            .eligible_cache
            .as_ref()
            .filter(|(cached, _)| *cached == key)
        {
            return *count;
        }
        let count = self.eligible_now().len();
        self.eligible_cache = Some((key, count));
        // Le libellé est dessiné avant que les critères de cette image soient lus : on redessine.
        ctx.request_repaint();
        count
    }

    fn generate(&mut self) {
        let _ = store::write_json("settings.json", &self.criteria);
        self.pool = self.eligible_now();
        self.detail = None;
        self.menu = generator::pick(
            &self.catalog,
            &self.pool,
            self.criteria.meals,
            &mut self.rng,
        );
        self.checked.clear();
        self.tab = Tab::Menu;
        self.notice = (self.menu.len() < self.criteria.meals).then(|| {
            (
                format!(
                    "Seulement {} recette(s) trouvée(s) sur {} : assouplis les critères.",
                    self.menu.len(),
                    self.criteria.meals
                ),
                true,
            )
        });
    }

    fn open_detail(&mut self, slot: usize) {
        let details = self
            .menu
            .get(slot)
            .and_then(|&i| catalog::details(&self.catalog[i].id));
        self.detail = Some((slot, details));
    }

    fn replace(&mut self, slot: usize) {
        match generator::replacement(&self.catalog, &self.pool, &self.menu, slot, &mut self.rng) {
            Some(r) => self.menu[slot] = r,
            None => {
                self.notice = Some((
                    "Aucune autre recette ne correspond aux critères.".into(),
                    true,
                ))
            }
        }
        if self.detail.as_ref().is_some_and(|(open, _)| *open == slot) {
            self.open_detail(slot);
        }
    }

    fn send_to_jow(&mut self) {
        if !store::has_token() {
            self.show_token = true;
            return;
        }
        let meals: Vec<(String, u32, bool)> = self
            .menu
            .iter()
            .map(|&i| {
                let r = &self.catalog[i];
                (r.id.clone(), self.covers(i), r.source == web::SOURCE)
            })
            .collect();
        self.ask_jow("Envoi du menu à Jow…", move |c| {
            JowReply::Shared((|| {
                let token = c.access_token()?;
                // Les recettes importées sont créées dans le compte Jow (une seule fois).
                let mut jow_meals = Vec::new();
                for (id, covers, imported) in &meals {
                    jow_meals.push(if *imported {
                        (web::ensure_uploaded(&c, &token, id, *covers)?, *covers, "user-generated")
                    } else {
                        (id.clone(), *covers, "jow")
                    });
                }
                c.share_menu(&token, &jow_meals)
            })())
        });
    }

    fn covers(&self, i: usize) -> u32 {
        self.criteria.people.max(self.catalog[i].min_covers)
    }

    fn poll(&mut self) {
        if let Some(task) = &mut self.catalog_task {
            let mut done = None;
            while let Ok(p) = task.rx.try_recv() {
                match p {
                    Progress::Message(m) => task.label = m,
                    Progress::Step(i, n) => {
                        task.label = format!("Téléchargement des recettes : {i} / {n}");
                        self.catalog_step = Some((i, n));
                    }
                    Progress::Done(r) => done = Some(r),
                }
            }
            if let Some(result) = done {
                self.catalog_task = None;
                match result {
                    Ok(recipes) => {
                        self.notice = Some((
                            format!("Catalogue à jour : {} recettes.", recipes.len()),
                            false,
                        ));
                        self.catalog = recipes;
                        self.menu.clear();
                        self.pool.clear();
                        self.detail = None;
                    }
                    Err(e) => {
                        self.notice =
                            Some((format!("Mise à jour du catalogue interrompue : {e}"), true))
                    }
                }
            }
        }

        self.poll_web();
        self.poll_retitle();
        self.poll_llm();

        let Some(reply) = self.jow_task.as_ref().and_then(|t| t.rx.try_recv().ok()) else {
            return;
        };
        self.jow_task = None;
        match reply {
            JowReply::Token(Ok(())) => {
                self.show_token = false;
                self.token_input.clear();
                self.notice = Some(("Connecté à Jow.".into(), false));
            }
            JowReply::Profile(Ok(profile)) => {
                // Le régime de Jow devient celui des critères (modifiable ensuite).
                self.criteria.diets = profile.diets.clone();
                // L'objectif Jow « Manger plus équilibré » coche l'envie Équilibré.
                if profile.goals.iter().any(|g| g == "moreBalancedDiet") && !self.criteria.tags.iter().any(|t| t == "balanced") {
                    self.criteria.tags.push("balanced".into());
                }
                let _ = store::write_json("settings.json", &self.criteria);
                self.notice = Some((
                    format!(
                        "Profil Jow synchronisé : {} équipements, {} ingrédients exclus.",
                        profile.tools.len(),
                        profile.excluded_tastes.len()
                    ),
                    false,
                ));
                self.profile = Some(profile);
            }
            JowReply::Shared(Ok(link)) => {
                let recipes: Vec<&Recipe> = self.menu.iter().map(|&i| &self.catalog[i]).collect();
                let items =
                    generator::shopping_list(&self.catalog, &self.menu, self.criteria.people);
                self.eligible_cache = None; // l'historique change : les recettes envoyées sont écartées
                if let Err(e) = store::record_menu(self.criteria.people, recipes, &items) {
                    self.notice = Some((
                        format!("Menu envoyé, mais pas enregistré dans l'historique : {e}"),
                        true,
                    ));
                }
                self.share = Some(Share {
                    qr: qrcode::QrCode::new(link.as_bytes()).ok(),
                    link,
                });
            }
            JowReply::Token(Err(e)) | JowReply::Profile(Err(e)) | JowReply::Shared(Err(e)) => {
                self.notice = Some((e, true))
            }
        }
    }

    /// Clé de l'état qui décide des recettes compatibles (critères, profil, catalogue).
    fn criteria_key(&self) -> String {
        format!(
            "{}|{}|{}",
            serde_json::to_string(&self.criteria).unwrap_or_default(),
            self.catalog.len(),
            serde_json::to_string(&self.profile).unwrap_or_default()
        )
    }

    /// Lance une recherche sur Marmiton tant qu'un terme n'a jamais été lu, ou quand trop peu de
    /// recettes correspondent aux critères.
    fn auto_search(&mut self, ctx: &egui::Context) {
        if !self.web.auto
            || self.preview.is_some()
            || self.web_task.is_some()
            || self.catalog_task.is_some()
            || self.jow_task.is_some() // le profil (régime) doit être à jour d'abord
            || self.catalog.is_empty()
            || self.web_runs >= MAX_WEB_RUNS
        {
            return;
        }
        let terms = web_suggestions(&self.criteria);
        if self.web_unexplored.as_ref().is_none_or(|(t, _)| *t != terms) {
            let unexplored = web::unexplored(&terms.split(", ").map(String::from).collect::<Vec<_>>());
            self.web_unexplored = Some((terms, unexplored));
        }
        let unexplored = self.web_unexplored.as_ref().is_some_and(|(_, u)| *u);
        if unexplored
            || (self.eligible_count(ctx) < WEB_TARGET
                && !self.web_exhausted.contains(&self.criteria_key()))
        {
            self.search_web();
        }
    }

    /// Relit les ingrédients des recettes importées avec les règles actuelles (sans le modèle).
    fn refresh_imported(&mut self) {
        let ids: Vec<String> = self
            .catalog
            .iter()
            .filter(|r| r.source == web::SOURCE)
            .map(|r| r.id.clone())
            .collect();
        let (tx, rx) = channel();
        let model = self.llm.model.clone();
        thread::spawn(move || web::refresh_imported(ids, model, tx));
        self.web_tally = WebTally::default();
        self.web_refreshing = true;
        self.web_step = None;
        self.web_stop = None;
        self.web_task = Some(Task {
            rx,
            label: "Mise à jour des ingrédients des recettes importées…".into(),
        });
    }

    fn search_web(&mut self) {
        let queries: Vec<String> = web_suggestions(&self.criteria)
            .split(", ")
            .map(String::from)
            .collect();
        let (tx, rx) = channel();
        let model = self.llm.model.clone();
        let stop = Arc::new(AtomicBool::new(false));
        self.web_stop = Some(stop.clone());
        thread::spawn(move || web::search(queries, model, stop, tx));
        self.web_runs += 1;
        self.web_tally = WebTally::default();
        self.web_step = None;
        self.web_task = Some(Task {
            rx,
            label: "Recherche de recettes sur Marmiton…".into(),
        });
    }

    /// Renomme en arrière-plan les recettes importées avant que le modèle ne donne les titres.
    fn start_retitle(&mut self) {
        let Some(model) = self.llm.model.clone().filter(|_| self.preview.is_none()) else {
            return;
        };
        let ids: Vec<String> = self
            .catalog
            .iter()
            .filter(|r| r.source == web::SOURCE)
            .map(|r| r.id.clone())
            .collect();
        if ids.is_empty() || self.retitle.is_some() {
            return;
        }
        let (tx, rx) = channel();
        thread::spawn(move || web::retitle(model, ids, tx));
        self.retitle = Some(rx);
    }

    fn poll_retitle(&mut self) {
        let Some(rx) = &self.retitle else {
            return;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok(recipe) => {
                    if let Some(r) = self.catalog.iter_mut().find(|r| r.id == recipe.id) {
                        *r = recipe;
                        changed = true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.retitle = None;
                    break;
                }
            }
        }
        if changed {
            let _ = catalog::save(&self.catalog);
        }
    }

    /// Oublie le journal des recherches et relit tout depuis la page 1.
    fn restart_web(&mut self) {
        self.web_restart = false;
        match web::reset_log() {
            Ok(()) => {
                self.web_exhausted.clear();
                self.web_unexplored = None;
                self.search_web();
            }
            Err(e) => self.notice = Some((format!("Journal des recherches non remis à zéro : {e}"), true)),
        }
    }

    fn poll_web(&mut self) {
        let Some(task) = &mut self.web_task else {
            return;
        };
        let (mut done, mut found) = (None, Vec::new());
        while let Ok(p) = task.rx.try_recv() {
            match p {
                web::Progress::Message(m) => task.label = m,
                web::Progress::Step(i, n) => {
                    task.label = format!("Marmiton : lecture des recettes {i} / {n}");
                    self.web_step = Some((i, n));
                }
                web::Progress::Found(doc) => found.push(doc),
                web::Progress::Done(r) => done = Some(r),
            }
        }
        // Chaque recette lue entre tout de suite au catalogue si elle convient : le nombre de
        // recettes compatibles monte pendant la recherche.
        let mut added = 0;
        for doc in found {
            if self.web_refreshing {
                // Mise à jour d'une recette importée : rien à filtrer.
                if let Some(i) = doc["id"].as_str().and_then(|id| self.catalog.iter().position(|r| r.id == id)) {
                    match catalog::add_web(&doc) {
                        Ok(r) => {
                            self.catalog[i] = r;
                            self.web_tally.updated += 1;
                            added += 1;
                        }
                        Err(e) => self.notice = Some((e, true)),
                    }
                }
                continue;
            }
            // Recette déjà importée, relue : on garde la nouvelle lecture.
            let existing = doc["id"].as_str().and_then(|id| {
                self.catalog.iter().position(|r| r.id == id && r.source == web::SOURCE)
            });
            if existing.is_none() && !self.wanted(&doc) {
                continue;
            }
            match catalog::add_web(&doc) {
                Ok(r) => {
                    added += 1;
                    match existing {
                        Some(i) => {
                            self.catalog[i] = r;
                            self.web_tally.updated += 1;
                        }
                        None => self.catalog.push(r), // les suivantes sont comparées à celle-ci aussi
                    }
                }
                Err(e) => self.notice = Some((e, true)),
            }
        }
        if added > 0 {
            self.eligible_cache = None;
            match catalog::save(&self.catalog) {
                Err(e) => self.notice = Some((format!("Catalogue non enregistré : {e}"), true)),
                Ok(()) => {
                    self.notice = Some((
                        format!(
                            "Marmiton : {} recette(s) ajoutée(s), {} mise(s) à jour pendant cette recherche.",
                            self.web_tally.added, self.web_tally.updated
                        ),
                        false,
                    ))
                }
            }
        }
        let Some(result) = done else {
            return;
        };
        self.web_task = None;
        self.web_stop = None;
        self.web_unexplored = None;
        if std::mem::take(&mut self.web_refreshing) {
            self.web_summary = Some(format!("Ingrédients relus : {} recettes importées mises à jour.", self.web_tally.updated));
            if let Err(e) = result {
                self.notice = Some((format!("Mise à jour des ingrédients interrompue : {e}"), true));
            }
            return;
        }
        if self.web_restart {
            self.restart_web();
            return;
        }
        let t = &self.web_tally;
        self.web_summary = Some(format!(
            "Dernière recherche : {} plats lus, {} ajoutés dont {} compatibles avec tes critères, {} mis à jour, {} doublons écartés.",
            t.read + t.updated, t.added, t.compatible, t.updated, t.duplicates
        ));
        if let Err(e) = result {
            self.notice = Some((format!("Recherche sur Marmiton interrompue : {e}"), true));
        }
        // Rien de nouveau pour ces critères : on n'insiste pas (le catalogue a pu grandir quand même).
        if self.web_tally.compatible == 0 {
            self.web_exhausted.insert(self.criteria_key());
        }
    }

    /// Recette lue sur le web absente du catalogue : elle est ajoutée même si elle ne respecte pas
    /// les critères actuels (ils peuvent changer) ; on compte celles qui les respectent.
    fn wanted(&mut self, doc: &serde_json::Value) -> bool {
        let Some(r) = catalog::trim(doc) else {
            return false;
        };
        self.web_tally.read += 1;
        if self.catalog.iter().any(|o| o.id == r.id) || web::duplicate_of(&self.catalog, &r).is_some() {
            self.web_tally.duplicates += 1;
            return false;
        }
        self.web_tally.added += 1;
        // Mêmes critères que le menu, sans les envies : elles servent à choisir, pas à importer.
        let criteria = Criteria {
            tags: vec![],
            top_rated: false,
            ..self.criteria.clone()
        };
        let compatible = !generator::eligible(
            std::slice::from_ref(&r),
            &criteria,
            self.owned_tools().as_ref(),
            self.excluded_tastes().as_ref(),
            &HashSet::new(),
        )
        .is_empty();
        self.web_tally.compatible += compatible as usize;
        true
    }

    fn llm_job(&mut self, job: llm::Job) {
        self.llm_pulling = match &job {
            llm::Job::Pull(name) => Some(name.clone()),
            _ => None,
        };
        let (tx, rx) = channel();
        thread::spawn(move || llm::run_job(job, tx));
        self.llm_step = None;
        self.llm_task = Some(Task {
            rx,
            label: "Vérification d'Ollama…".into(),
        });
    }

    fn poll_llm(&mut self) {
        let Some(task) = &mut self.llm_task else {
            return;
        };
        let mut done = None;
        while let Ok(p) = task.rx.try_recv() {
            match p {
                llm::Progress::Message(m) => task.label = m,
                llm::Progress::Step(got, total) => {
                    let gb = |b: u64| format!("{:.1}", b as f64 / 1e9).replace('.', ",");
                    let name = task.label.split(" : ").next().unwrap_or_default().trim_end_matches('…').to_string();
                    task.label = format!("{name} : {} / {} Go", gb(got), gb(total));
                    self.llm_step = Some(((got / 1_000_000) as usize, (total / 1_000_000) as usize));
                }
                llm::Progress::Done(r) => done = Some(r),
            }
        }
        let Some(result) = done else {
            return;
        };
        self.llm_task = None;
        match result {
            Ok(status) => {
                if let Some(pulled) = self.llm_pulling.take()
                    && self.llm.model.is_none()
                {
                    self.llm.model = Some(pulled);
                    let _ = self.llm.save();
                }
                // Le modèle choisi a disparu (supprimé hors de l'app) : on n'en utilise plus.
                if let (llm::Status::Running(models), Some(chosen)) = (&status, &self.llm.model)
                    && !models.iter().any(|m| &m.name == chosen)
                {
                    self.llm.model = None;
                    let _ = self.llm.save();
                }
                self.llm_status = Some(status);
            }
            Err(e) => {
                self.notice = Some((format!("Modèle local : {e}"), true));
                self.llm_job(llm::Job::Refresh);
            }
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(PAGE_MARGIN, 12))
                    .stroke(Stroke::new(1.0_f32, p.line)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (mark, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    ui.painter().rect_filled(mark, 7, p.accent);
                    ui.painter().circle_filled(mark.center(), 4.0, p.on_accent);
                    ui.label(theme::heading("Jow Menus", 18.0).color(p.ink));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("{} recettes", self.catalog.len())).color(p.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let token_label = if store::has_token() {
                            "Compte Jow"
                        } else {
                            "Connecter Jow"
                        };
                        if ui.button(token_label).clicked() {
                            self.show_token = true;
                        }
                        if ui.button("Profil Jow").clicked() {
                            self.show_tools = true;
                        }
                        if ui.button("Recettes du web").clicked() {
                            self.show_web = true;
                        }
                        if ui
                            .add_enabled(
                                self.catalog_task.is_none(),
                                egui::Button::new("Mettre à jour le catalogue"),
                            )
                            .clicked()
                        {
                            self.refresh_catalog(true);
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let busy = self
            .catalog_task
            .as_ref()
            .map(|t| t.label.clone())
            .or_else(|| self.jow_task.as_ref().map(|t| t.label.clone()))
            .or_else(|| self.web_task.as_ref().map(|t| t.label.clone()))
            .or_else(|| self.llm_task.as_ref().map(|t| t.label.clone()));
        if busy.is_none() && self.notice.is_none() {
            return;
        }
        let p = palette_of(ctx);
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .inner_margin(Margin::symmetric(PAGE_MARGIN, 10))
                    .stroke(Stroke::new(1.0_f32, p.line)),
            )
            .show(ctx, |ui| {
                if let Some(label) = busy {
                    ui.horizontal(|ui| {
                        let step = if self.catalog_task.is_some() {
                            self.catalog_step
                        } else if self.web_task.is_some() {
                            self.web_step
                        } else if self.llm_task.is_some() {
                            self.llm_step
                        } else {
                            None
                        };
                        match step {
                            Some((i, n)) => {
                                // Barre fine maison : rail visible dans les deux thèmes, texte à côté.
                                let (bar, _) =
                                    ui.allocate_exact_size(Vec2::new(320.0, 6.0), Sense::hover());
                                ui.painter().rect_filled(bar, 3, p.line);
                                let done = bar.width() * i as f32 / n.max(1) as f32;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(bar.min, Vec2::new(done, bar.height())),
                                    3,
                                    p.accent,
                                );
                                ui.label(RichText::new(label).color(p.ink));
                            }
                            None => {
                                ui.add(egui::Spinner::new().color(p.accent));
                                ui.label(RichText::new(label).color(p.ink));
                            }
                        }
                    });
                }
                let mut close = false;
                if let Some((message, is_error)) = &self.notice {
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        ui.painter().circle_filled(
                            dot.center(),
                            4.0,
                            if *is_error { p.error } else { p.ok },
                        );
                        ui.label(RichText::new(message).color(p.ink));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = ui.small_button("Fermer").clicked()
                        });
                    });
                }
                if close {
                    self.notice = None;
                }
            });
    }

    fn criteria_panel(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        let mut generate = false;
        let eligible = self.eligible_count(ctx);
        egui::SidePanel::left("criteria")
            .resizable(false)
            .exact_width(320.0)
            // Pas de marge sur le panneau : la zone de défilement va bord à bord et le padding est à l'intérieur.
            .frame(egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0_f32, p.line)))
            .show(ctx, |ui| {
                // Le bouton reste visible en bas du panneau ; les critères défilent au-dessus.
                egui::TopBottomPanel::bottom("generate")
                    .frame(egui::Frame::new().inner_margin(Margin { left: 24, right: 24, top: 14, bottom: 22 }))
                    .show_inside(ui, |ui| {
                        generate = theme::primary_button(ui, "Générer le menu", !self.catalog.is_empty(), Some(ui.available_width())).clicked();
                        let count = if self.catalog.is_empty() {
                            String::new()
                        } else {
                            match eligible {
                                0 => "Aucune recette compatible".to_string(),
                                1 => "1 recette compatible".to_string(),
                                n => format!("{n} recettes compatibles"),
                            }
                        };
                        ui.add_space(4.0);
                        ui.vertical_centered(|ui| ui.label(RichText::new(count).size(12.5).color(p.muted)));
                    });
                egui::CentralPanel::default().frame(egui::Frame::new()).show_inside(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Padding dans le contenu défilant : la barre flottante passe par-dessus le padding droit.
                    egui::Frame::new().inner_margin(Margin { left: 24, right: 24, top: 22, bottom: 8 }).show(ui, |ui| {
                    ui.label(theme::heading("Critères", 20.0).color(p.ink));
                    ui.add_space(10.0);
                    let c = &mut self.criteria;
                    let row = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui) -> egui::Response| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).color(p.ink));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| add(ui));
                        });
                    };

                    theme::overline(ui, "La semaine");
                    row(ui, "Repas", &mut |ui| theme::stepper(ui, &mut c.meals, Step { min: 1.0, max: 14.0, step: 1.0, decimals: 0, unit: "", zero: None }));
                    row(ui, "Personnes", &mut |ui| theme::stepper(ui, &mut c.people, Step { min: 1.0, max: 12.0, step: 1.0, decimals: 0, unit: "", zero: None }));
                    row(ui, "Sans répétition", &mut |ui| {
                        theme::stepper(ui, &mut c.fresh_weeks, Step { min: 0.0, max: 12.0, step: 1.0, decimals: 0, unit: "sem.", zero: None }).on_hover_text("Écarte les recettes des derniers menus envoyés")
                    });
                    ui.add_space(12.0);

                    theme::overline(ui, "Activité physique");
                    for activity in Activity::ALL {
                        ui.radio_value(&mut c.activity, activity, activity.label());
                    }
                    let (kcal, protein) = c.activity.minimums();
                    ui.label(RichText::new(format!("Plats d'au moins {kcal} kcal et {protein} g de protéines par portion")).color(p.muted).size(12.5));
                    ui.add_space(12.0);

                    theme::overline(ui, "Limites");
                    row(ui, "Temps max.", &mut |ui| {
                        theme::stepper(ui, &mut c.max_time, Step { min: 0.0, max: 240.0, step: 5.0, decimals: 0, unit: "min", zero: Some("aucun") })
                    });
                    row(ui, "Prix max. / pers.", &mut |ui| {
                        theme::stepper(ui, &mut c.max_price, Step { min: 0.0, max: 20.0, step: 0.5, decimals: 2, unit: "€", zero: Some("aucun") })
                    });
                    row(ui, "Note min.", &mut |ui| {
                        theme::stepper(ui, &mut c.min_rating, Step { min: 0.0, max: 5.0, step: 0.1, decimals: 1, unit: "/ 5", zero: Some("aucune") })
                        .on_hover_text("Écarte aussi les recettes qui n'ont pas encore d'avis")
                    });
                    ui.add_space(12.0);

                    theme::overline(ui, "Régime");
                    toggle_grid(ui, "diets", &DIETS, &mut c.diets);
                    ui.add_space(12.0);

                    theme::overline(ui, "Envies");
                    toggle_grid(ui, "tags", &TAGS, &mut c.tags);
                    ui.add_space(12.0);

                    theme::overline(ui, "Filtres");
                    ui.checkbox(&mut c.seasonal, "Recettes de saison");
                    ui.checkbox(&mut c.top_rated, "Les mieux notées");
                    match &self.profile {
                        Some(profile) => {
                            ui.checkbox(&mut c.use_tools, "Selon mes équipements");
                            ui.checkbox(
                                &mut c.use_tastes,
                                format!("Sans mes ingrédients exclus ({})", profile.excluded_tastes.len()),
                            )
                            .on_hover_text(profile.excluded_tastes.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "));
                        }
                        None => {
                            ui.label(RichText::new("Synchronise ton profil Jow pour filtrer selon tes équipements et tes goûts.").size(12.5).color(p.muted));
                        }
                    }
                    ui.add_space(4.0);
                    ui.add(egui::TextEdit::singleline(&mut c.avoid).hint_text("Ingrédients à éviter, ex. chèvre, céleri").desired_width(f32::INFINITY));
                    });
                });
                });
            });
        if generate {
            self.generate();
        }
    }

    fn central(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::symmetric(PAGE_MARGIN, 24))).show(ctx, |ui| {
            if self.catalog.is_empty() {
                let busy = self.catalog_task.is_some();
                let text = if busy {
                    "Le catalogue se construit, il apparaîtra ici dans un instant."
                } else {
                    "Télécharge les recettes Jow une première fois (environ 30 minutes, l'app peut rester ouverte en fond)."
                };
                if empty_state(ui, "Le catalogue est vide", text, (!busy).then_some("Mettre à jour le catalogue")) {
                    self.refresh_catalog(true);
                }
                return;
            }
            if self.menu.is_empty() {
                if empty_state(ui, "Prêt pour la semaine ?", "Règle tes critères à gauche : l'app ne garde que des plats complets, variés et de saison.", Some("Générer le menu")) {
                    self.generate();
                }
                return;
            }

            if self.detail.is_some() {
                self.recipe_page(ui);
                return;
            }
            let items = generator::shopping_list(&self.catalog, &self.menu, self.criteria.people);
            let total: f64 = self.menu.iter().map(|&i| self.catalog[i].price_cents as f64 * self.covers(i) as f64).sum::<f64>() / 100.0;
            let kcal = self.menu.iter().map(|&i| self.catalog[i].kcal).sum::<f64>() / self.menu.len() as f64;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(theme::heading("Ta semaine", 28.0).color(p.ink));
                    // Les recettes importées n'ont pas de prix Jow : le total ne les compte pas.
                    let unpriced = self.menu.iter().filter(|&&i| self.catalog[i].price_cents == 0).count();
                    let total = match unpriced {
                        0 => format!("environ {:.0} € au total", total.round()),
                        n => format!("environ {:.0} € hors {n} recette(s) importée(s)", total.round()),
                    };
                    let summary = format!(
                        "{} repas · {} personnes · {total} · {:.0} kcal par portion en moyenne",
                        self.menu.len(),
                        self.criteria.people,
                        kcal
                    );
                    ui.label(RichText::new(summary).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let sending = self.jow_task.is_some();
                    if theme::primary_button(ui, if sending { "Envoi…" } else { "Envoyer à Jow" }, !sending, None)
                        .on_hover_text("Crée le menu dans ton compte Jow et affiche un QR code")
                        .clicked()
                    {
                        self.send_to_jow();
                    }
                });
            });
            ui.add_space(14.0);
            theme::segmented(ui, &mut self.tab, &[(Tab::Menu, "Menu".into()), (Tab::Shopping, format!("Liste de courses · {}", items.len()))]);
            ui.add_space(16.0);
            match self.tab {
                Tab::Menu => self.menu_cards(ui),
                Tab::Shopping => self.shopping(ui, &items),
            }
        });
    }

    fn menu_cards(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let available = ui.available_width() - 12.0; // marge pour la barre de défilement
                let columns = ((available + GAP) / (CARD_MIN_WIDTH + GAP))
                    .floor()
                    .max(1.0) as usize;
                // Les cartes s'étirent pour que la grille touche les deux bords.
                let width = (available - GAP * (columns - 1) as f32) / columns as f32;
                for (row, chunk) in self.menu.chunks(columns).enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for (col, &idx) in chunk.iter().enumerate() {
                            match recipe_card(ui, &self.catalog[idx], width) {
                                CardAction::None => {}
                                act => action = Some((row * columns + col, act)),
                            }
                        }
                    });
                    ui.add_space(GAP);
                }
            });
        match action {
            Some((slot, CardAction::Replace)) => self.replace(slot),
            Some((slot, CardAction::Open)) => self.open_detail(slot),
            _ => {}
        }
    }

    /// Fiche recette : photo, infos, ingrédients pour le nombre de personnes, étapes.
    fn recipe_page(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let Some((slot, details)) = &self.detail else {
            return;
        };
        let slot = *slot;
        let Some(&idx) = self.menu.get(slot) else {
            return;
        };
        let r = &self.catalog[idx];
        let covers = self.criteria.people.max(r.min_covers);
        let (mut back, mut replace) = (false, false);
        egui::ScrollArea::vertical()
            .id_salt(("fiche", &r.id)) // chaque recette s'ouvre en haut de page
            .auto_shrink(false)
            .show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 12.0); // marge pour la barre de défilement
            back = ui.button("Retour au menu").clicked();
            ui.add_space(18.0);

            let width = ui.available_width();
            let image_width = (width * 0.46).min(620.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(image_width, image_width * 0.72), Sense::hover());
                paint_cover(ui, &r.image_url, rect, 1.0, CornerRadius::same(R_CARD), &p);
                ui.vertical(|ui| {
                    ui.set_width(width - image_width - 32.0);
                    ui.label(theme::heading(&r.title, 30.0).color(p.ink));
                    ui.add_space(2.0);
                    rating_line(ui, r, &p, 14.0, false);
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        theme::chip(ui, &format!("{:.0} kcal", r.kcal));
                        theme::chip(ui, &format!("{:.0} g de protéines", r.protein));
                        match details {
                            Some(d) if d.prep_time + d.cook_time > 0 => {
                                theme::chip(ui, &format!("{} min · préparation {} min, cuisson {} min", r.total_time, d.prep_time, d.cook_time))
                            }
                            _ => theme::chip(ui, &format!("{} min", r.total_time)),
                        }
                        if r.price_cents > 0 {
                            theme::chip(ui, &format!("{} € / pers.", format!("{:.2}", r.price_cents as f64 / 100.0).replace('.', ",")));
                        }
                        if !r.nutriscore.is_empty() {
                            theme::chip(ui, &format!("Nutri-score {}", r.nutriscore));
                        }
                    });
                    if let Some(d) = details {
                        if let Some(original) = &d.original_title {
                            ui.add_space(8.0);
                            ui.label(RichText::new(format!("Titre d'origine : « {original} »")).size(12.5).color(p.muted));
                        }
                        if !d.description.is_empty() {
                            ui.add_space(14.0);
                            ui.label(RichText::new(&d.description).size(15.5).color(p.ink));
                        }
                        if !d.tip.is_empty() {
                            ui.add_space(12.0);
                            egui::Frame::new().fill(p.chip).corner_radius(R_CONTROL + 4).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                theme::overline(ui, "Astuce");
                                ui.label(RichText::new(&d.tip).color(p.ink));
                            });
                        }
                    }
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        replace = ui.button("Remplacer cette recette").on_hover_text("Tirer une autre recette pour ce repas").clicked();
                        ui.add_space(8.0);
                        let site = if r.source == web::SOURCE { "Voir la recette d'origine ↗" } else { "Voir sur jow.fr ↗" };
                        ui.hyperlink_to(RichText::new(site).size(13.0), &r.url);
                    });
                });
            });
            ui.add_space(28.0);

            let Some(d) = details else {
                ui.label(RichText::new("Le détail de cette recette n'est pas encore téléchargé : mets à jour le catalogue.").color(p.muted));
                return;
            };
            let left = (width * 0.36).max(300.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    card_frame(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(theme::heading("Ingrédients", 20.0).color(p.ink));
                            ui.label(RichText::new(format!("pour {covers} personnes")).color(p.muted));
                        });
                        ui.add_space(8.0);
                        ingredient_rows(ui, &r.ingredients, covers, &p);
                        if !d.basics.is_empty() {
                            ui.add_space(12.0);
                            theme::overline(ui, "Dans le placard");
                            ingredient_rows(ui, &d.basics, covers, &p);
                        }
                    });
                    ui.add_space(GAP);
                    card_frame(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::overline(ui, "Par portion");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            for (label, amount, unit) in &d.nutrition {
                                theme::chip(ui, &format!("{label} {amount:.0} {unit}"));
                            }
                        });
                        if !r.tools.is_empty() {
                            ui.add_space(12.0);
                            theme::overline(ui, "Équipement");
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                for t in &r.tools {
                                    theme::chip(ui, t);
                                }
                            });
                        }
                    });
                });
                ui.vertical(|ui| {
                    // Place restante : la colonne des ingrédients peut s'élargir selon son contenu.
                    ui.set_width(ui.available_width());
                    card_frame(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(theme::heading("Préparation", 20.0).color(p.ink));
                        ui.add_space(10.0);
                        for (n, step) in d.steps.iter().enumerate() {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                let (dot, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 13.0, p.accent);
                                ui.painter().text(dot.center(), egui::Align2::CENTER_CENTER, format!("{}", n + 1), egui::FontId::new(13.0, egui::FontFamily::Name(theme::HEADING.into())), p.on_accent);
                                ui.add(egui::Label::new(RichText::new(step).size(15.0).color(p.ink)).wrap());
                            });
                            ui.add_space(10.0);
                        }
                    });
                });
            });
            ui.add_space(24.0);
        });
        if back {
            self.detail = None;
        }
        if replace {
            self.replace(slot);
        }
    }

    fn shopping(&mut self, ui: &mut egui::Ui, items: &[generator::Item]) {
        let p = theme::palette(ui);
        card_frame(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(theme::heading(format!("{} produits", items.len()), 18.0).color(p.ink));
                ui.label(
                    RichText::new(format!("pour {} personnes", self.criteria.people))
                        .color(p.muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Copier la liste").clicked() {
                        let text: Vec<String> = items
                            .iter()
                            .map(|i| format!("- {} : {}", i.name, i.display_quantity()))
                            .collect();
                        ui.ctx().copy_text(text.join("\n"));
                        self.notice = Some(("Liste copiée dans le presse-papiers.".into(), false));
                    }
                });
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Grid::new("shopping")
                        .num_columns(4)
                        .striped(false)
                        .spacing([28.0, 10.0])
                        .min_col_width(32.0)
                        .show(ui, |ui| {
                            for item in items {
                                theme::thumb(ui, &item.image_url, 32.0);
                                let key = format!("{}|{}", item.name, item.unit);
                                let mut done = self.checked.contains(&key);
                                let name = if done {
                                    RichText::new(&item.name).strikethrough().color(p.muted)
                                } else {
                                    RichText::new(&item.name).color(p.ink)
                                };
                                if ui.checkbox(&mut done, name).changed() {
                                    if done {
                                        self.checked.insert(key)
                                    } else {
                                        self.checked.remove(&key)
                                    };
                                }
                                ui.label(
                                    theme::heading(item.display_quantity(), 14.5).color(if done {
                                        p.muted
                                    } else {
                                        p.ink
                                    }),
                                );
                                ui.label(
                                    RichText::new(item.recipes.join(" · "))
                                        .size(12.5)
                                        .color(p.muted),
                                );
                                ui.end_row();
                            }
                        });
                });
        });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        let mut close_share = false;
        if let Some(share) = &self.share {
            let mut open = true;
            modal(ctx, "Ton menu est prêt dans Jow", &mut open, |ui| {
                ui.set_width(360.0);
                ui.label(RichText::new("Scanne ce code avec ton iPhone : le menu s'ouvre dans l'app Jow. Ajoute les recettes puis lance les courses.").color(p.ink));
                ui.add_space(14.0);
                if let Some(qr) = &share.qr {
                    ui.vertical_centered(|ui| draw_qr(ui, qr, 240.0));
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button("Copier le lien").clicked() {
                        ui.ctx().copy_text(share.link.clone());
                    }
                    ui.hyperlink_to("Ouvrir le lien", &share.link);
                });
            });
            close_share = !open;
        }
        if close_share {
            self.share = None;
        }

        let mut open = self.show_token;
        let mut submit = false;
        modal(ctx, "Connexion à Jow", &mut open, |ui| {
            ui.set_width(440.0);
            if store::has_token() {
                ui.label(
                    RichText::new(
                        "Tu es connecté. Colle un nouveau jeton seulement si Jow refuse l'actuel.",
                    )
                    .color(p.muted),
                );
                ui.add_space(8.0);
            }
            for (n, step) in [
                "Connecte-toi sur jow.fr dans ton navigateur (avec Apple).",
                "Ouvre les outils de développement (⌥⌘I), onglet Réseau, puis recharge la page.",
                "Filtre « auth » et ouvre la requête auth, onglet Réponse.",
                "Copie la valeur de refreshToken et colle-la ci-dessous.",
            ]
            .iter()
            .enumerate()
            {
                ui.horizontal_top(|ui| {
                    ui.label(theme::heading(format!("{}.", n + 1), 14.5).color(p.accent));
                    ui.label(RichText::new(*step).color(p.ink));
                });
            }
            ui.add_space(8.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.token_input)
                    .password(true)
                    .hint_text("refreshToken")
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                RichText::new("Ce jeton donne accès à ton compte Jow : il reste sur ce Mac.")
                    .size(12.5)
                    .color(p.muted),
            );
            ui.add_space(10.0);
            submit = theme::primary_button(
                ui,
                "Enregistrer",
                !self.token_input.trim().is_empty() && self.jow_task.is_none(),
                None,
            )
            .clicked();
        });
        self.show_token = open;
        if submit {
            let token = self.token_input.trim().to_string();
            self.ask_jow("Vérification du jeton…", move |c| {
                JowReply::Token(c.login(&token).map(|_| ()))
            });
        }

        let mut open = self.show_tools;
        let mut sync = false;
        modal(ctx, "Profil Jow", &mut open, |ui| {
            ui.set_width(440.0);
            ui.label(
                RichText::new("L'app reprend de ton profil Jow ton régime, les ingrédients que tu exclus et tes équipements, comme le fait l'app Jow.")
                    .color(p.ink),
            );
            match &self.profile {
                Some(profile) => {
                    let section =
                        |ui: &mut egui::Ui, title: &str, items: Vec<String>, empty: &str| {
                            ui.add_space(12.0);
                            theme::overline(ui, title);
                            if items.is_empty() {
                                ui.label(RichText::new(empty).color(p.muted));
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                for item in &items {
                                    theme::chip(ui, item);
                                }
                            });
                        };
                    let diets = DIETS
                        .iter()
                        .filter(|(k, _)| profile.diets.iter().any(|d| d == k))
                        .map(|(_, l)| l.to_string())
                        .collect();
                    section(ui, "Régime", diets, "Aucun régime particulier.");
                    let goals = GOALS
                        .iter()
                        .filter(|(k, _)| profile.goals.iter().any(|g| g == k))
                        .map(|(_, l)| l.to_string())
                        .collect();
                    section(ui, "Objectifs", goals, "Aucun objectif choisi dans Jow.");
                    section(
                        ui,
                        "Ingrédients exclus",
                        profile
                            .excluded_tastes
                            .iter()
                            .map(|t| t.name.clone())
                            .collect(),
                        "Aucun.",
                    );
                    section(
                        ui,
                        "Équipements",
                        profile.tools.iter().map(|t| t.name.clone()).collect(),
                        "Aucun.",
                    );
                }
                None => {
                    ui.add_space(10.0);
                    ui.label(RichText::new("Pas encore synchronisé.").color(p.muted));
                }
            }
            ui.add_space(14.0);
            ui.label(RichText::new("Modifie ton profil dans l'app Jow, puis synchronise : le régime remplace celui des critères.").size(12.5).color(p.muted));
            ui.add_space(6.0);
            sync =
                theme::primary_button(ui, "Synchroniser depuis Jow", self.jow_task.is_none(), None)
                    .clicked();
        });
        self.show_tools = open;
        if sync {
            if store::has_token() {
                self.ask_jow("Synchronisation du profil Jow…", |c| {
                    JowReply::Profile(c.sync_profile())
                });
            } else {
                self.show_token = true;
            }
        }
    }
}

fn palette_of(ctx: &egui::Context) -> Palette {
    theme::palette_for(ctx.style().visuals.dark_mode)
}

/// Fenêtre modale : voile sur l'app, titre et bouton de fermeture ; Échap ou un clic à côté la ferme.
/// Recherches proposées selon le régime : des sources de protéines compatibles.
/// Recherches Marmiton : des ingrédients variés plutôt que des noms de plats. Les protéines
/// s'ajoutent d'un régime au suivant (vegan ⊂ végétarien ⊂ pescétarien ⊂ sans régime), avec
/// légumes et céréales, communs à tous. Chaque recherche lit une page (~15 plats) par terme.
fn web_suggestions(c: &Criteria) -> String {
    const VEGAN: &str = "tofu, tempeh, seitan, protéines de soja, lentilles, lentilles corail, \
         pois chiches, haricots rouges, haricots blancs, haricots noirs, fèves, edamame, \
         pois cassés, noix de cajou, steak végétal, haché végétal, nuggets végétaux, \
         saucisses végétales, lardons végétaux, jambon végétal, émincés végétaux";
    const VEGETARIAN: &str = "œufs, halloumi, feta, ricotta, chèvre, mozzarella, comté, parmesan";
    const PESCATARIAN: &str = "saumon, thon, cabillaud, colin, truite, maquereau, sardines, \
         crevettes, moules, noix de Saint-Jacques, calamars";
    const MEAT: &str = "poulet, dinde, bœuf, porc, veau, agneau, canard, saucisse, jambon";
    const PLANTS: &str = "champignons, aubergine, courgette, butternut, potimarron, patate douce, \
         poireau, épinards, brocoli, chou-fleur, chou, poivron, tomate, carotte, \
         petits pois, haricots verts, fenouil, betterave, céleri, quinoa, boulgour, \
         sarrasin, riz complet, semoule, polenta, gnocchis";
    let has = |d: &str| c.diets.iter().any(|x| x == d);
    let mut groups = vec![VEGAN];
    if !has("vegan") {
        groups.push(VEGETARIAN);
        if !has("vegetarian") {
            groups.push(PESCATARIAN);
            if !has("pescatarian") {
                groups.push(MEAT);
            }
        }
    }
    groups.push(PLANTS);
    // Un terme de chaque groupe à tour de rôle : chaque recherche (12 termes) les couvre tous.
    let mut lists: Vec<std::vec::IntoIter<&str>> = groups
        .iter()
        .map(|g| g.split(", ").collect::<Vec<_>>().into_iter())
        .collect();
    let mut terms = Vec::new();
    while lists.iter().any(|l| l.len() > 0) {
        terms.extend(lists.iter_mut().filter_map(|l| l.next()));
    }
    terms.join(", ")
}

impl App {
    fn web_window(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        let mut open = self.show_web;
        let (mut open_llm, mut search_now, mut auto) = (false, false, self.web.auto);
        let (mut restart, mut refresh) = (false, false);
        let imported = self.catalog.iter().filter(|r| r.source == web::SOURCE).count();
        let busy = self.web_task.is_some();
        modal(ctx, "Recettes du web", &mut open, |ui| {
            ui.set_width(540.0);
            ui.label(
                RichText::new(format!("Quand moins de {WEB_TARGET} recettes correspondent à tes critères, l'app cherche des plats sur Marmiton et ajoute ceux qui les respectent (activité, régime, ingrédients exclus…) et qui ne sont pas déjà au catalogue. Ils sont créés dans ton compte Jow quand un menu les contient."))
                    .color(p.ink),
            );
            ui.add_space(10.0);
            ui.checkbox(&mut auto, "Chercher automatiquement");
            ui.label(RichText::new(format!("Ingrédients recherchés, 12 par recherche en commençant par les moins explorés : {}.", web_suggestions(&self.criteria))).size(12.5).color(p.muted));
            ui.add_space(10.0);
            theme::overline(ui, "Catalogue");
            ui.label(RichText::new(format!("{imported} recette(s) importée(s) de Marmiton.")).color(p.ink));
            if let Some(summary) = &self.web_summary {
                ui.label(RichText::new(summary).size(12.5).color(p.muted));
            }
            ui.add_space(6.0);
            search_now = ui
                .add_enabled(!busy, egui::Button::new("Chercher maintenant"))
                .on_hover_text("Lit la page suivante de chaque recherche, même si assez de recettes correspondent déjà")
                .clicked();
            refresh = ui
                .add_enabled(!busy, egui::Button::new("Mettre à jour les ingrédients"))
                .on_hover_text("Relit les ingrédients des recettes importées avec les règles actuelles, sans repasser par le modèle (quelques minutes, puis quelques secondes les fois suivantes)")
                .clicked();
            restart = ui
                .add_enabled(!self.web_restart && !self.web_refreshing, egui::Button::new("Tout relire depuis le début"))
                .on_hover_text("Repart de la page 1 de chaque recherche et relit toutes les recettes ; celles déjà importées sont mises à jour (ingrédients, régime, titre)")
                .clicked();
            ui.add_space(12.0);
            theme::overline(ui, "Modèle local");
            ui.horizontal(|ui| {
                let model = self.llm.model.as_deref().unwrap_or("aucun");
                ui.label(RichText::new(format!("{model} : complète les recettes importées (régime, envies, quantités comme « 1 bloc de tofu » → 200 g).")).size(12.5).color(p.muted));
            });
            if ui.button("Gérer le modèle…").clicked() {
                open_llm = true;
            }
        });
        self.show_web = open;
        if auto != self.web.auto {
            self.web.auto = auto;
            if let Err(e) = self.web.save() {
                self.notice = Some((format!("Réglage non enregistré : {e}"), true));
            }
        }
        if refresh {
            self.refresh_imported();
        } else if restart {
            self.web_restart = true;
            // Recherche en cours : on l'arrête, la relecture part quand elle s'est arrêtée.
            match (&mut self.web_task, &self.web_stop) {
                (Some(task), Some(stop)) => {
                    stop.store(true, Ordering::Relaxed);
                    task.label = "Arrêt de la recherche en cours avant de tout relire…".into();
                }
                _ => self.restart_web(),
            }
        } else if search_now {
            self.search_web();
        }
        if open_llm {
            self.show_llm = true;
            self.llm_job(llm::Job::Refresh);
        }
    }

    fn llm_window(&mut self, ctx: &egui::Context) {
        let p = palette_of(ctx);
        let mut open = self.show_llm;
        let mut job = None;
        let mut choose: Option<Option<String>> = None;
        let busy = self.llm_task.is_some();
        modal(ctx, "Modèle local", &mut open, |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new("Un petit modèle de langage, sur ce Mac (Ollama), traduit les quantités que Jow ne lit pas (« 1 bloc de tofu », « 1 poignée d'amandes ») en grammes ou millilitres. Rien n'est envoyé sur internet.")
                    .color(p.ink),
            );
            ui.add_space(12.0);
            match &self.llm_status {
                None => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().color(p.accent));
                        ui.label(RichText::new("Vérification d'Ollama…").color(p.muted));
                    });
                }
                Some(llm::Status::Missing) => {
                    ui.label(RichText::new("Ollama n'est pas installé.").color(p.ink));
                    ui.add_space(6.0);
                    if llm::can_install() {
                        if theme::primary_button(ui, "Installer Ollama", !busy, None).clicked() {
                            job = Some(llm::Job::Install);
                        }
                        ui.label(RichText::new("Avec Homebrew, environ 1 minute.").size(12.5).color(p.muted));
                    } else {
                        ui.hyperlink_to("Télécharger Ollama sur ollama.com ↗", "https://ollama.com/download");
                        if ui.button("J'ai installé Ollama").clicked() {
                            job = Some(llm::Job::Refresh);
                        }
                    }
                }
                Some(llm::Status::Stopped) => {
                    ui.label(RichText::new("Ollama est installé mais arrêté.").color(p.ink));
                    ui.add_space(6.0);
                    if theme::primary_button(ui, "Démarrer Ollama", !busy, None).clicked() {
                        job = Some(llm::Job::Start);
                    }
                }
                Some(llm::Status::Running(installed)) => {
                    theme::overline(ui, "Modèle utilisé");
                    let mut current = self.llm.model.clone();
                    if ui.radio_value(&mut current, None, "Aucun : les quantités non lues restent en texte").changed() {
                        choose = Some(None);
                    }
                    ui.add_space(10.0);
                    theme::overline(ui, "Modèles");
                    // Les modèles proposés, puis ceux installés autrement.
                    let mut rows: Vec<(String, String, String)> = llm::SUGGESTED
                        .iter()
                        .map(|(n, l, d)| (n.to_string(), l.to_string(), d.to_string()))
                        .collect();
                    for m in installed {
                        if !rows.iter().any(|(n, _, _)| *n == m.name) {
                            let size = format!("{:.1} Go", m.bytes as f64 / 1e9).replace('.', ",");
                            rows.push((m.name.clone(), m.name.clone(), size));
                        }
                    }
                    for (name, label, note) in rows {
                        let is_installed = installed.iter().any(|m| m.name == name);
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(is_installed, |ui| {
                                if ui.radio(current.as_deref() == Some(name.as_str()), "").clicked() {
                                    choose = Some(Some(name.clone()));
                                }
                            });
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&label).color(p.ink));
                                ui.label(RichText::new(&note).size(12.5).color(p.muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if is_installed {
                                    if ui.add_enabled(!busy, egui::Button::new("Supprimer")).clicked() {
                                        job = Some(llm::Job::Delete(name.clone()));
                                    }
                                } else if ui.add_enabled(!busy, egui::Button::new("Télécharger")).clicked() {
                                    job = Some(llm::Job::Pull(name.clone()));
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new("Les gros modèles se trompent moins sur les poids usuels mais prennent plus de place et de mémoire.").size(12.5).color(p.muted));
                }
            }
        });
        self.show_llm = open;
        if let Some(model) = choose {
            self.llm.model = model;
            if let Err(e) = self.llm.save() {
                self.notice = Some((format!("Choix du modèle non enregistré : {e}"), true));
            }
            self.start_retitle();
        }
        if let Some(job) = job {
            self.llm_job(job);
        }
    }
}

fn modal(ctx: &egui::Context, title: &str, open: &mut bool, content: impl FnOnce(&mut egui::Ui)) {
    if !*open {
        return;
    }
    let p = palette_of(ctx);
    let frame = egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.line))
        .corner_radius(R_CARD)
        .inner_margin(Margin::same(24))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 36,
            spread: 0,
            color: p.shadow,
        });
    let mut close = false;
    let response = egui::Modal::new(egui::Id::new(title))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(
            if ctx.style().visuals.dark_mode {
                140
            } else {
                90
            },
        ))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::heading(title, 20.0).color(p.ink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = ui.button("Fermer").clicked()
                });
            });
            ui.add_space(12.0);
            content(ui);
        });
    if close || response.should_close() {
        *open = false;
    }
}

fn card_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.line))
        .corner_radius(R_CARD)
        .inner_margin(Margin::symmetric(20, 16))
        .shadow(Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: p.shadow.gamma_multiply(0.5),
        })
}

/// Écran d'attente centré ; renvoie vrai si son bouton a été cliqué.
fn empty_state(ui: &mut egui::Ui, title: &str, text: &str, action: Option<&str>) -> bool {
    let p = theme::palette(ui);
    let mut clicked = false;
    ui.add_space((ui.available_height() / 2.0 - 90.0).max(0.0));
    ui.vertical_centered(|ui| {
        ui.set_max_width(440.0);
        ui.label(theme::heading(title, 26.0).color(p.ink));
        ui.add_space(6.0);
        ui.label(RichText::new(text).color(p.muted));
        if let Some(label) = action {
            ui.add_space(18.0);
            clicked = theme::primary_button(ui, label, true, None).clicked();
        }
    });
    clicked
}

/// Photo recadrée pour remplir son cadre ; `zoom` > 1 l'agrandit dans le cadre.
fn paint_cover(
    ui: &mut egui::Ui,
    url: &str,
    rect: Rect,
    zoom: f32,
    radius: CornerRadius,
    p: &Palette,
) {
    ui.painter().rect_filled(rect, radius, p.chip);
    if url.is_empty() {
        return;
    }
    match egui::Image::new(url).load_for_size(ui.ctx(), rect.size()) {
        Ok(TexturePoll::Ready { texture }) => {
            let (image_ratio, frame_ratio) = (
                texture.size.x / texture.size.y,
                rect.width() / rect.height(),
            );
            let (w, h) = if image_ratio > frame_ratio {
                (frame_ratio / image_ratio, 1.0)
            } else {
                (1.0, image_ratio / frame_ratio)
            };
            let uv = Rect::from_center_size(pos2(0.5, 0.5), Vec2::new(w / zoom, h / zoom));
            egui::Image::from_texture(texture)
                .uv(uv)
                .corner_radius(radius)
                .paint_at(ui, rect);
        }
        Ok(TexturePoll::Pending { .. }) => {
            egui::Spinner::new()
                .color(p.muted)
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(22.0)));
        }
        Err(_) => {}
    }
}

#[derive(PartialEq)]
enum CardAction {
    None,
    Open,
    Replace,
}

/// Ligne « famille · ★ note (avis) ».
/// Cases à cocher sur deux colonnes ; `selected` contient les clés cochées.
fn toggle_grid(ui: &mut egui::Ui, id: &str, options: &[(&str, &str)], selected: &mut Vec<String>) {
    // Deux colonnes de largeur égale ; les libellés longs passent à la ligne au lieu de déborder.
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(14.0, 6.0);
        for pair in options.chunks(2) {
            ui.columns(2, |cols| {
                for (col, (key, label)) in cols.iter_mut().zip(pair) {
                    let mut on = selected.iter().any(|k| k == key);
                    if col.checkbox(&mut on, *label).changed() {
                        selected.retain(|k| k != key);
                        if on {
                            selected.push(key.to_string());
                        }
                    }
                }
            });
        }
    });
}

/// Note puis origine (famille Jow, ou « Marmiton »), sur une ligne : l'origine est coupée
/// (« … ») si la place manque, la note reste toujours visible.
fn rating_line(ui: &mut egui::Ui, r: &Recipe, p: &Palette, size: f32, compact: bool) {
    let imported = r.source == web::SOURCE;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if r.rating_count > 0 {
            theme::star(ui, size - 0.5, p.accent);
            ui.label(
                theme::heading(format!("{:.1}", r.stars()).replace('.', ","), size).color(p.ink),
            )
            .on_hover_text(format!(
                "Note {} sur 5, {} avis",
                if imported { "Marmiton" } else { "Jow" },
                r.rating_count
            ));
            let count = if compact {
                format!("({})", r.rating_count)
            } else {
                format!("({} avis)", r.rating_count)
            };
            ui.label(RichText::new(count).size(size).color(p.muted));
        } else {
            ui.label(RichText::new("Pas encore d'avis").size(size).color(p.muted));
        }
        ui.label(RichText::new("·").size(size).color(p.muted));
        let origin = if imported { "Marmiton" } else { r.family.as_str() };
        ui.add(egui::Label::new(RichText::new(origin).size(size).color(p.muted)).truncate());
    });
}

/// Ingrédients avec leurs quantités pour `covers` parts.
fn ingredient_rows(
    ui: &mut egui::Ui,
    ingredients: &[catalog::Ingredient],
    covers: u32,
    p: &Palette,
) {
    egui::Grid::new(ui.next_auto_id())
        .num_columns(3)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for ing in ingredients {
                theme::thumb(ui, &ing.image_url, 32.0);
                let name = if ing.optional {
                    format!("{} (facultatif)", ing.name)
                } else {
                    ing.name.clone()
                };
                ui.label(RichText::new(name).color(p.ink));
                // Recettes importées : « sel, poivre » n'ont pas de quantité.
                let quantity = if ing.qty_per_cover > 0.0 {
                    generator::format_quantity(ing.qty_per_cover * covers as f64, &ing.unit)
                } else {
                    "selon le goût".to_string()
                };
                ui.label(theme::heading(quantity, 14.5).color(p.ink));
                ui.end_row();
            }
        });
}

/// Carte d'une recette : se soulève et zoome la photo au survol ; un clic ouvre la fiche.
fn recipe_card(ui: &mut egui::Ui, r: &Recipe, width: f32) -> CardAction {
    let p = theme::palette(ui);
    let (slot, response) = ui.allocate_exact_size(Vec2::new(width, CARD_HEIGHT), Sense::click());
    let (open, hovered) = (response.clicked(), response.contains_pointer());
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.id().with(("card", &r.id)), hovered, 0.18);
    let card = slot.translate(Vec2::new(0.0, -2.0 * t));
    let shadow = Shadow {
        offset: [0, (3.0 + 5.0 * t) as i8],
        blur: (10.0 + 14.0 * t) as u8,
        spread: 0,
        color: p.shadow.gamma_multiply(0.6 + 0.4 * t),
    };
    ui.painter().add(shadow.as_shape(card, R_CARD));
    ui.painter().rect_filled(card, R_CARD, p.card);

    let image = Rect::from_min_size(card.min, Vec2::new(width, CARD_IMAGE));
    paint_cover(
        ui,
        &r.image_url,
        image,
        1.0 + 0.03 * t,
        CornerRadius {
            nw: R_CARD,
            ne: R_CARD,
            sw: 0,
            se: 0,
        },
        &p,
    );
    ui.painter().rect_stroke(
        card,
        R_CARD,
        Stroke::new(1.0_f32, p.line),
        StrokeKind::Inside,
    );

    let content = Rect::from_min_max(
        image.left_bottom() + Vec2::new(16.0, 14.0),
        card.max - Vec2::new(16.0, 14.0),
    );
    let mut body = ui.new_child(
        UiBuilder::new()
            .max_rect(content)
            .layout(Layout::top_down(Align::Min)),
    );
    body.spacing_mut().item_spacing.y = 4.0;
    body.set_max_width(content.width()); // rien ne déborde de la carte
    body.label(theme::heading(&r.title, 17.0).color(p.ink));
    rating_line(&mut body, r, &p, 12.5, true);
    body.add_space(6.0);
    body.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        theme::chip(ui, &format!("{:.0} kcal", r.kcal));
        theme::chip(ui, &format!("{:.0} g prot.", r.protein));
        theme::chip(ui, &format!("{} min", r.total_time));
        if r.price_cents > 0 {
            theme::chip(
                ui,
                &format!(
                    "{} € / pers.",
                    format!("{:.2}", r.price_cents as f64 / 100.0).replace('.', ",")
                ),
            );
        }
    });
    if !r.tools.is_empty() {
        body.add_space(4.0);
        body.add(
            egui::Label::new(RichText::new(r.tools.join(" · ")).size(12.5).color(p.muted))
                .truncate(),
        );
    }

    let actions = Rect::from_min_max(pos2(content.min.x, content.max.y - 32.0), content.max);
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(actions)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let replace = row
        .button("Remplacer")
        .on_hover_text("Tirer une autre recette")
        .clicked();
    let view = row
        .with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.button("Voir la recette").clicked()
        })
        .inner;
    if replace {
        CardAction::Replace
    } else if open || view {
        CardAction::Open
    } else {
        CardAction::None
    }
}

fn draw_qr(ui: &mut egui::Ui, code: &qrcode::QrCode, size: f32) {
    const QUIET: usize = 3;
    let width = code.width();
    let module = (size / (width + 2 * QUIET) as f32).floor();
    let side = module * (width + 2 * QUIET) as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    ui.painter().rect_filled(rect, R_CONTROL, Color32::WHITE);
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let min =
                    rect.min + Vec2::new((x + QUIET) as f32 * module, (y + QUIET) as f32 * module);
                ui.painter().rect_filled(
                    Rect::from_min_size(min, Vec2::splat(module)),
                    0.0,
                    Color32::from_rgb(0x22, 0x1C, 0x16),
                );
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.auto_search(ctx);
        // Échap ferme la fiche recette (les fenêtres modales gèrent Échap elles-mêmes).
        let modal_open = self.share.is_some() || self.show_token || self.show_tools || self.show_web || self.show_llm;
        if self.detail.is_some() && !modal_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.detail = None;
        }
        if self.catalog_task.is_some() || self.jow_task.is_some() || self.web_task.is_some() || self.llm_task.is_some() || self.retitle.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        self.top_bar(ctx);
        self.status_bar(ctx);
        self.criteria_panel(ctx);
        self.central(ctx);
        self.windows(ctx);
        self.web_window(ctx);
        self.llm_window(ctx);
        if let Some(preview) = &mut self.preview {
            preview.tick(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_terms_are_clean_and_unique() {
        for diets in [vec![], vec!["vegetarian"], vec!["vegan"], vec!["pescatarian"]] {
            let c = Criteria { diets: diets.iter().map(|d| d.to_string()).collect(), ..Criteria::default() };
            let all = web_suggestions(&c);
            let terms: Vec<&str> = all.split(", ").collect();
            assert!(terms.len() >= 18, "{diets:?} : {}", terms.len());
            assert!(terms.iter().all(|t| !t.is_empty() && t.trim() == *t && !t.contains('\n')), "{terms:?}");
            let unique: HashSet<&&str> = terms.iter().collect();
            assert_eq!(unique.len(), terms.len(), "{diets:?}");
        }
    }
}

#[cfg(test)]
mod interleave_tests {
    use super::*;

    #[test]
    fn each_search_covers_every_group() {
        let c = Criteria { diets: vec!["vegetarian".into()], ..Criteria::default() };
        let all = web_suggestions(&c);
        let first: Vec<&str> = all.split(", ").take(12).collect();
        for expected in ["tofu", "œufs", "champignons"] {
            assert!(first.contains(&expected), "{first:?}");
        }
        assert!(all.contains("steak végétal") && !all.contains("saumon"));
    }
}

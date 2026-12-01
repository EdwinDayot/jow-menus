//! Mode aperçu pour vérifier le rendu sans intervention :
//!   JOW_MENUS_PREVIEW=/chemin/capture.png  JOW_MENUS_PREVIEW_VIEW=menu|recipe|courses|share|profile|web|llm|progress|empty
//!   JOW_MENUS_PREVIEW_THEME=light|dark
//! L'app s'ouvre sur cet état, attend le chargement des photos, enregistre la fenêtre et se ferme.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;

const SETTLE: Duration = Duration::from_secs(8);

pub struct Preview {
    pub view: String,
    path: PathBuf,
    start: Instant,
    requested: bool,
}

impl Preview {
    pub fn from_env() -> Option<Self> {
        let path = std::env::var("JOW_MENUS_PREVIEW").ok()?;
        let view = std::env::var("JOW_MENUS_PREVIEW_VIEW").unwrap_or_else(|_| "menu".into());
        Some(Self {
            view,
            path: path.into(),
            start: Instant::now(),
            requested: false,
        })
    }

    pub fn theme() -> Option<egui::Theme> {
        match std::env::var("JOW_MENUS_PREVIEW_THEME").ok()?.as_str() {
            "dark" => Some(egui::Theme::Dark),
            "light" => Some(egui::Theme::Light),
            _ => None,
        }
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(Duration::from_millis(200));
        let settle = std::env::var("JOW_MENUS_PREVIEW_SETTLE")
            .ok()
            .and_then(|s| s.parse().ok())
            .map(Duration::from_secs)
            .unwrap_or(SETTLE);
        if !self.requested && self.start.elapsed() > settle {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.requested = true;
        }
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| {
                if let egui::Event::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        if let Some(img) = shot {
            let pixels: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            let saved = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, pixels)
                .map(|b| b.save(&self.path));
            if let Some(Err(e)) = saved {
                eprintln!("capture non enregistrée : {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

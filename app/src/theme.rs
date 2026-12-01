//! Identité visuelle : police système Avenir Next, palette chaude (clair et sombre),
//! une seule échelle d'arrondis, et les composants maison (bouton principal, pastilles, onglets).

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Response, RichText, Sense, Shadow, Stroke, TextStyle, Theme, Vec2,
};

/// Arrondis : contrôles, cartes, fenêtres.
pub const R_CONTROL: u8 = 5;
pub const R_CARD: u8 = 14;
pub const R_PILL: u8 = 12;

pub const HEADING: &str = "heading";

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub chip: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_press: Color32,
    pub on_accent: Color32,
    pub ok: Color32,
    pub error: Color32,
    pub shadow: Color32,
}

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xF7, 0xF3, 0xEC),
    panel: Color32::from_rgb(0xEF, 0xE8, 0xDD),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    ink: Color32::from_rgb(0x22, 0x1C, 0x16),
    muted: Color32::from_rgb(0x75, 0x69, 0x5C),
    line: Color32::from_rgb(0xE3, 0xD9, 0xCB),
    chip: Color32::from_rgb(0xF4, 0xEE, 0xE5),
    accent: Color32::from_rgb(0xD9, 0x4F, 0x28),
    accent_hover: Color32::from_rgb(0xC4, 0x43, 0x1F),
    accent_press: Color32::from_rgb(0xAB, 0x39, 0x18),
    on_accent: Color32::WHITE,
    ok: Color32::from_rgb(0x2F, 0x7D, 0x4F),
    error: Color32::from_rgb(0xB9, 0x3A, 0x27),
    shadow: Color32::from_rgba_premultiplied(0x30, 0x20, 0x10, 0x22),
};

const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x15, 0x12, 0x0F),
    panel: Color32::from_rgb(0x1C, 0x18, 0x14),
    card: Color32::from_rgb(0x25, 0x20, 0x1B),
    ink: Color32::from_rgb(0xF3, 0xEC, 0xE3),
    muted: Color32::from_rgb(0xA8, 0x9C, 0x8E),
    line: Color32::from_rgb(0x36, 0x2F, 0x28),
    chip: Color32::from_rgb(0x30, 0x2A, 0x24),
    accent: Color32::from_rgb(0xEC, 0x65, 0x3C),
    accent_hover: Color32::from_rgb(0xF2, 0x78, 0x52),
    accent_press: Color32::from_rgb(0xD5, 0x55, 0x2E),
    on_accent: Color32::WHITE,
    ok: Color32::from_rgb(0x6C, 0xC2, 0x8E),
    error: Color32::from_rgb(0xF0, 0x7A, 0x63),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 0x60),
};

pub fn palette_for(dark: bool) -> Palette {
    if dark { DARK } else { LIGHT }
}

pub fn palette(ui: &egui::Ui) -> Palette {
    palette_for(ui.visuals().dark_mode)
}

/// Avenir Next (police système de macOS) ; les polices d'egui restent en secours (symboles).
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let Ok(bytes) = std::fs::read("/System/Library/Fonts/Avenir Next.ttc") else {
        return fonts;
    };
    let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    for (name, index) in [("avenir-regular", 7), ("avenir-demibold", 2)] {
        let mut data = FontData::from_static(bytes);
        data.index = index;
        fonts.font_data.insert(name.into(), Arc::new(data));
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "avenir-regular".into());
    let mut heading = vec!["avenir-demibold".to_string()];
    heading.extend(
        fonts.families[&FontFamily::Proportional]
            .iter()
            .skip(1)
            .cloned(),
    );
    fonts
        .families
        .insert(FontFamily::Name(HEADING.into()), heading);
    fonts
}

fn visuals(p: Palette, dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.extreme_bg_color = if dark { p.bg } else { p.card };
    v.faint_bg_color = p.chip;
    v.code_bg_color = p.chip;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.accent;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0_f32, p.on_accent);
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(R_CARD);
    v.menu_corner_radius = CornerRadius::same(R_CONTROL);
    v.window_shadow = Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: p.shadow,
    };

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.weak_bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    let hover = p.line;
    for (state, fill) in [
        (&mut w.inactive, p.chip),
        (&mut w.hovered, hover),
        (&mut w.active, hover),
        (&mut w.open, hover),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0_f32, p.ink);
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = CornerRadius::same(R_CONTROL);
        state.expansion = 0.0;
    }
    // Survol : le contrôle s'éclaircit et grandit d'un pixel ; clic : il se resserre.
    w.hovered.expansion = 1.0;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.muted.gamma_multiply(0.5));
    w.active.expansion = -0.5;
    // Cases à cocher et champs : fond de carte et contour lisible ; boutons : fond pastille.
    w.inactive.bg_fill = p.card;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45));
    v
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals_of(Theme::Light, visuals(LIGHT, false));
    ctx.set_visuals_of(Theme::Dark, visuals(DARK, true));
    ctx.all_styles_mut(|style| {
        let heading = FontFamily::Name(HEADING.into());
        style.text_styles = [
            (TextStyle::Heading, FontId::new(24.0, heading)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::proportional(14.5)),
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.icon_width = 18.0;
        style.spacing.icon_width_inner = 10.0;
        style.spacing.window_margin = Margin::same(20);
        style.animation_time = 0.15;
    });
}

pub fn heading(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .family(FontFamily::Name(HEADING.into()))
        .size(size)
}

/// Petit titre de section, en capitales discrètes.
pub fn overline(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.5)
            .color(p.muted)
            .family(FontFamily::Name(HEADING.into())),
    );
}

/// Bouton d'action principale : couleur d'accent, plus sombre au survol, enfoncé au clic.
pub fn primary_button(
    ui: &mut egui::Ui,
    text: &str,
    enabled: bool,
    width: Option<f32>,
) -> Response {
    let p = palette(ui);
    let font = FontId::new(15.0, FontFamily::Name(HEADING.into()));
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, p.on_accent);
    let size = Vec2::new(width.unwrap_or(galley.size().x + 32.0), 38.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let pressed = enabled && response.is_pointer_button_down_on();
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id, enabled && response.hovered(), 0.12);
    let fill = if !enabled {
        p.accent.gamma_multiply(0.4)
    } else if pressed {
        p.accent_press
    } else {
        lerp(p.accent, p.accent_hover, t)
    };
    let rect = if pressed {
        rect.shrink(1.0)
    } else {
        rect.translate(Vec2::new(0.0, -t))
    };
    if enabled && !pressed {
        ui.painter().rect_filled(
            rect.translate(Vec2::new(0.0, 2.0)),
            R_CONTROL,
            p.shadow.gamma_multiply(t),
        );
    }
    ui.painter().rect_filled(rect, R_CONTROL, fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.on_accent);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

/// Pastille d'information (calories, temps…). Dessinée d'un bloc pour passer à la ligne entière.
pub fn chip(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(12.5), p.ink);
    let (rect, _) = ui.allocate_exact_size(galley.size() + Vec2::new(18.0, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, R_PILL, p.chip);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.ink);
}

/// Nombres manipulables par le compteur (entiers des critères, notes, prix).
pub trait StepValue: Copy {
    fn to_f64(self) -> f64;
    fn from_f64(v: f64) -> Self;
}

impl StepValue for u32 {
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v.round().max(0.0) as u32
    }
}

impl StepValue for usize {
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v.round().max(0.0) as usize
    }
}

impl StepValue for f64 {
    fn to_f64(self) -> f64 {
        self
    }
    fn from_f64(v: f64) -> Self {
        v
    }
}

impl StepValue for f32 {
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v as f32
    }
}

/// Lit un nombre tapé à la main : « 4,5 », « 4.5 », « 30 min », « 12 € » ; « aucun » ou vide : 0.
pub fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase();
    if text.is_empty() || text.starts_with("aucun") {
        return Some(0.0);
    }
    let number: String = text
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.')
        .map(|c| if c == ',' { '.' } else { c })
        .collect();
    number.parse().ok()
}

/// Réglages d'un compteur : bornes, pas, décimales affichées, unité, libellé de zéro.
pub struct Step<'a> {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub decimals: usize,
    /// Affichée à droite du champ (« min », « € », « / 5 »…).
    pub unit: &'a str,
    /// Texte du champ quand la valeur vaut 0 (« aucun » : pas de limite).
    pub zero: Option<&'a str>,
}

/// Compteur « − valeur unité + » : la valeur se tape à la main (clic) ou se glisse, et − / +
/// avancent d'un pas en restant sur la grille du pas. Renvoie la réponse du champ de valeur.
pub fn stepper<T: StepValue>(ui: &mut egui::Ui, value: &mut T, spec: Step) -> Response {
    let p = palette(ui);
    let Step {
        min,
        max,
        step,
        decimals,
        unit,
        zero,
    } = spec;
    // Disposition de droite à gauche (ligne de critères) : « + », l'unité, le champ, puis « − ».
    // Champ et unité ont des largeurs fixes pour que toutes les lignes soient alignées.
    let mut v = value.to_f64();
    // Compteur compact : la ligne doit laisser la place au libellé dans la barre latérale.
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.spacing_mut().button_padding.x = 4.0;
    let plus = step_button(ui, false, v < max);
    let (unit_rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 28.0), Sense::hover());

    ui.painter().text(
        unit_rect.left_center(),
        Align2::LEFT_CENTER,
        unit,
        FontId::proportional(13.5),
        p.muted,
    );
    let field = ui.add_sized(
        [58.0, 28.0],
        egui::DragValue::new(&mut v)
            .range(min..=max)
            .speed(step)
            .custom_formatter(|x, _| match zero {
                Some(label) if x == 0.0 => label.to_string(),
                _ => format!("{x:.decimals$}").replace('.', ","),
            })
            .custom_parser(parse_number),
    );
    let minus = step_button(ui, true, v > min);
    let snap = |x: f64| ((x / step).round() * step * 1e6).round() / 1e6;
    if plus.clicked() {
        v = snap(snap(v) + step).min(max);
    }
    if minus.clicked() {
        v = snap(snap(v) - step).max(min);
    }
    *value = T::from_f64(v);
    field
}

/// Bouton rond « − » ou « + », dessiné (pas de glyphe), désactivé aux bornes.
fn step_button(ui: &mut egui::Ui, minus: bool, enabled: bool) -> Response {
    let p = palette(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), sense);
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id, enabled && response.hovered(), 0.12);
    let pressed = enabled && response.is_pointer_button_down_on();
    let fill = if pressed {
        p.muted.gamma_multiply(0.35)
    } else {
        lerp(p.card, p.line, t)
    };
    let radius = if pressed { 10.5 } else { 11.0 };
    ui.painter()
        .circle(rect.center(), radius, fill, Stroke::new(1.0_f32, p.line));
    let ink = if enabled {
        p.ink
    } else {
        p.muted.gamma_multiply(0.5)
    };
    let c = rect.center();
    ui.painter().line_segment(
        [c - Vec2::new(4.5, 0.0), c + Vec2::new(4.5, 0.0)],
        Stroke::new(1.6_f32, ink),
    );
    if !minus {
        ui.painter().line_segment(
            [c - Vec2::new(0.0, 4.5), c + Vec2::new(0.0, 4.5)],
            Stroke::new(1.6_f32, ink),
        );
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Étoile pleine dessinée (aucune dépendance à un glyphe de police).
pub fn star(ui: &mut egui::Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let c = rect.center();
    let (outer, inner) = (size / 2.0, size / 5.0);
    let points: Vec<egui::Pos2> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { outer } else { inner };
            let a = std::f32::consts::PI * (i as f32 / 5.0) - std::f32::consts::FRAC_PI_2;
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    // Polygone concave : on le dessine en triangles depuis le centre.
    for i in 0..10 {
        ui.painter().add(egui::Shape::convex_polygon(
            vec![c, points[i], points[(i + 1) % 10]],
            color,
            Stroke::NONE,
        ));
    }
}

/// Vignette ronde d'ingrédient : l'image Jow est recadrée pour remplir le cercle et découpée en rond.
pub fn thumb(ui: &mut egui::Ui, url: &str, size: f32) {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let round = CornerRadius::same((size / 2.0).round() as u8);
    ui.painter().rect_filled(rect, round, p.chip);
    if url.is_empty() {
        return;
    }
    if let Ok(egui::load::TexturePoll::Ready { texture }) =
        egui::Image::new(url).load_for_size(ui.ctx(), rect.size())
    {
        // Recadrage « cover » : on garde le carré central de l'image.
        let ratio = texture.size.x / texture.size.y;
        let (w, h) = if ratio > 1.0 {
            (1.0 / ratio, 1.0)
        } else {
            (1.0, ratio)
        };
        let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), Vec2::new(w, h));
        egui::Image::from_texture(texture)
            .uv(uv)
            .corner_radius(round)
            .paint_at(ui, rect);
    }
    ui.painter().rect_stroke(
        rect,
        round,
        Stroke::new(1.0_f32, p.line),
        egui::StrokeKind::Inside,
    );
}

/// Onglets en contrôle segmenté.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, String)]) {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .corner_radius(R_CONTROL + 2)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (option, label) in options {
                    let selected = *value == *option;
                    let font = FontId::new(
                        14.5,
                        if selected {
                            FontFamily::Name(HEADING.into())
                        } else {
                            FontFamily::Proportional
                        },
                    );
                    let galley = ui.painter().layout_no_wrap(
                        label.clone(),
                        font,
                        if selected { p.ink } else { p.muted },
                    );
                    let (rect, response) = ui.allocate_exact_size(
                        Vec2::new(galley.size().x + 28.0, 32.0),
                        Sense::click(),
                    );
                    let t = ui.ctx().animate_bool_with_time(
                        response.id,
                        response.hovered() && !selected,
                        0.12,
                    );
                    if selected {
                        ui.painter().rect_filled(
                            rect.translate(Vec2::new(0.0, 1.0)),
                            R_CONTROL,
                            p.shadow.gamma_multiply(0.6),
                        );
                        ui.painter().rect_filled(rect, R_CONTROL, p.card);
                    } else if t > 0.0 {
                        ui.painter()
                            .rect_filled(rect, R_CONTROL, p.line.gamma_multiply(t));
                    }
                    ui.painter()
                        .galley(rect.center() - galley.size() / 2.0, galley, p.ink);
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *value = *option;
                    }
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::parse_number;

    #[test]
    fn parse_typed_numbers() {
        assert_eq!(parse_number("4,5"), Some(4.5));
        assert_eq!(parse_number("4.5 / 5"), Some(4.5));
        assert_eq!(parse_number("30 min"), Some(30.0));
        assert_eq!(parse_number("12,50 €"), Some(12.5));
        assert_eq!(parse_number("aucun"), Some(0.0));
        assert_eq!(parse_number(""), Some(0.0));
        assert_eq!(parse_number("abc"), None);
    }
}

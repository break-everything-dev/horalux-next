//! The Style page: a gallery of every style rendered with the current face
//! and format, then quick tweaks (font, colour, size, opacity) and, behind
//! an expander, the `[appearance.override]` TOML.

use eframe::egui::{
    self, Align2, Color32, Id, Key, PopupCloseBehavior, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use horalux_core::config::{Appearance, Config, limits};
use horalux_core::style::{Style, StyleInfo, merge_tables};

use crate::app::HoraluxApp;
use crate::paint::{self, Icon};
use crate::pickers;
use crate::render::{ThumbKind, config_hash};
use crate::stage;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, setting_row};

/// UI state of the Style page.
#[derive(Debug, Default)]
pub struct StyleUi {
    /// Gallery search.
    pub query: String,
    /// Gallery tag filter.
    pub tag: Option<String>,
    /// Focus the search field on the next frame (Ctrl+F).
    pub focus_search: bool,
    /// Font search.
    pub font_query: String,
    /// The colour field's text.
    pub hex: String,
    /// The override TOML being edited.
    pub override_text: String,
    /// Why the override TOML is not applied.
    pub override_error: Option<String>,
    /// Reload the override text from the draft on the next frame.
    pub sync_override: bool,
    /// The advanced section is open.
    pub advanced_open: bool,
    synced: bool,
}

/// Styles matching the search words and the tag.
pub fn filter_styles<'a>(styles: &'a [StyleInfo], query: &str, tag: Option<&str>) -> Vec<&'a StyleInfo> {
    styles
        .iter()
        .filter(|s| tag.is_none_or(|t| s.tags.iter().any(|x| x == t)))
        .filter(|s| {
            pickers::matches(query, &format!("{} {} {} {}", s.name, s.id, s.description, s.tags.join(" ")))
        })
        .collect()
}

/// Tags that describe construction rather than look; not offered as filters.
const STRUCTURAL_TAGS: [&str; 2] = ["panel", "no-panel"];

/// The most common tags, most frequent first (ties alphabetically).
pub fn top_tags(styles: &[StyleInfo], max: usize) -> Vec<String> {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for s in styles {
        for t in s.tags.iter().filter(|t| !STRUCTURAL_TAGS.contains(&t.as_str())) {
            *counts.entry(t.as_str()).or_default() += 1;
        }
    }
    let mut tags: Vec<(&str, usize)> = counts.into_iter().collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    tags.into_iter().take(max).map(|(t, _)| t.to_owned()).collect()
}

/// Check override TOML against the chosen style; the table to store, or why not.
pub fn parse_override(text: &str, style_table: Option<&toml::Table>) -> Result<toml::Table, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_owned())?;
    let mut merged = style_table.cloned().unwrap_or_default();
    merge_tables(&mut merged, &table);
    Style::from_table(merged)?;
    Ok(table)
}

impl HoraluxApp {
    pub(crate) fn page_style(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let draft = self.session.draft().clone();
        if !self.ui.style.synced || self.ui.style.sync_override {
            self.ui.style.override_text = override_text(&draft.appearance);
            self.ui.style.override_error = None;
            self.ui.style.synced = true;
            self.ui.style.sync_override = false;
        }
        let mut config = draft.clone();
        let total = self.daemon.styles.len();
        let count = if total == 1 { "1 style".to_owned() } else { format!("{total} styles") };
        widgets::section(ui, tokens, "Style", &format!("{count}, shown with your clock settings."), |ui| {
            self.gallery(ui, tokens, &mut config);
        });
        widgets::section(ui, tokens, "Adjust", "These apply on top of the style.", |ui| {
            self.tweaks(ui, tokens, &mut config);
        });
        self.advanced(ui, tokens, &mut config);
        if config != draft {
            self.set_draft(config);
        }
    }

    fn gallery(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let tags = top_tags(&self.daemon.styles, 6);
        ui.horizontal_wrapped(|ui| {
            let search = widgets::search_field(ui, tokens, &mut self.ui.style.query, "Search styles", 170.0);
            if std::mem::take(&mut self.ui.style.focus_search) {
                search.request_focus();
            }
            ui.add_space(space::XS);
            if widgets::chip(ui, tokens, "All", self.ui.style.tag.is_none()).clicked() {
                self.ui.style.tag = None;
            }
            for tag in tags {
                let selected = self.ui.style.tag.as_deref() == Some(tag.as_str());
                if widgets::chip(ui, tokens, &capitalise(&tag), selected).clicked() {
                    self.ui.style.tag = if selected { None } else { Some(tag) };
                }
            }
        });
        ui.add_space(space::M);
        let styles: Vec<StyleInfo> =
            filter_styles(&self.daemon.styles, &self.ui.style.query, self.ui.style.tag.as_deref())
                .into_iter()
                .cloned()
                .collect();
        if styles.is_empty() {
            widgets::caption(ui, tokens, "No style matches. Try another word or tag.");
            return;
        }
        let gap = space::M;
        let (cols, w) = pickers::tile_size(ui.available_width(), styles.len(), gap, 168.0);
        let h = 128.0;
        let ppp = ui.ctx().pixels_per_point();
        // The thumbnails share the clock settings; their appearance is the style's own.
        let mut base = Config { clock: config.clock.clone(), ..Config::default() };
        base.clock.timezone = config.clock.timezone.clone();
        let basis = config_hash(&base);
        for (i, row) in styles.chunks(cols).enumerate() {
            if i > 0 {
                ui.add_space(gap);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for info in row {
                    let (rect, response) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                    let selected = config.appearance.style == info.id;
                    let name = format!("{} style: {}", info.name, info.description);
                    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, &name));
                    let r = f32::from(radius::TILE);
                    let thumb_rect = Rect::from_min_size(rect.min, vec2(w, h - 40.0));
                    let painter = ui.painter_at(thumb_rect);
                    stage::paint_backdrop(&painter, thumb_rect, self.backdrop);
                    let mut style_config = base.clone();
                    style_config.appearance.style = info.id.clone();
                    // Render lazily: only cards scrolled into view ask for a thumbnail.
                    let thumb = if ui.is_rect_visible(rect) {
                        self.renders
                            .thumb(ThumbKind::Style(info.id.clone()), ppp * 0.55, basis, || style_config)
                    } else {
                        None
                    };
                    if let Some(t) = thumb {
                        let (img, _) = t.place_in(thumb_rect.shrink2(vec2(10.0, 8.0)));
                        painter.image(
                            t.texture.id(),
                            img,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        painter.text(
                            thumb_rect.center(),
                            Align2::CENTER_CENTER,
                            &info.name,
                            font::title(),
                            Color32::from_white_alpha(200),
                        );
                    }
                    let p = ui.painter();
                    // Round the thumbnail's top corners into the card.
                    let info_rect = Rect::from_min_max(pos2(rect.left(), thumb_rect.bottom()), rect.max);
                    p.rect_filled(
                        info_rect,
                        egui::CornerRadius { nw: 0, ne: 0, sw: radius::TILE, se: radius::TILE },
                        if selected { tokens.accent_soft() } else { tokens.raised },
                    );
                    mask_top_corners(p, thumb_rect, r, tokens.surface);
                    let stroke = if selected {
                        Stroke::new(2.0_f32, tokens.accent_fg)
                    } else if response.hovered() {
                        Stroke::new(1.0_f32, fade(tokens.text, 0.35))
                    } else {
                        Stroke::new(1.0_f32, tokens.line)
                    };
                    p.rect_stroke(rect, r, stroke, StrokeKind::Inside);
                    p.text(
                        info_rect.left_center() + vec2(12.0, -8.0),
                        Align2::LEFT_CENTER,
                        &info.name,
                        font::label(),
                        tokens.text,
                    );
                    let sub = info
                        .tags
                        .iter()
                        .filter(|t| !STRUCTURAL_TAGS.contains(&t.as_str()))
                        .take(2)
                        .map(|t| capitalise(t))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    p.with_clip_rect(info_rect.shrink(4.0)).text(
                        info_rect.left_center() + vec2(12.0, 9.0),
                        Align2::LEFT_CENTER,
                        sub,
                        font::caption(),
                        tokens.text_dim,
                    );
                    if selected {
                        let c = pos2(rect.right() - 16.0, rect.top() + 16.0);
                        p.circle_filled(c, 10.0, tokens.accent);
                        paint::icon(
                            p,
                            Rect::from_center_size(c, vec2(12.0, 12.0)),
                            Icon::Check,
                            tokens.on_accent,
                        );
                    }
                    widgets::focus_ring(ui, &response, rect, r, tokens);
                    let tip = if info.builtin {
                        info.description.clone()
                    } else {
                        format!("{} (your style)", info.description)
                    };
                    if response.on_hover_text(tip).clicked() {
                        config.appearance.style = info.id.clone();
                    }
                }
            });
        }
    }

    fn tweaks(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let (style, _) = self.registry.resolve(&Appearance {
            font: String::new(),
            color: None,
            ..config.appearance.clone()
        });
        // A style may list fallbacks ("Inter,Noto Sans,sans-serif"); name the first.
        let style_font = style.font.family.split(',').next().unwrap_or("").trim().to_owned();
        let style_color = pickers::to_color32(style.text.fill.primary());
        let font_help = if config.appearance.font.is_empty() {
            format!("The style's font: {style_font}")
        } else {
            String::new()
        };
        setting_row(ui, tokens, "Font", &font_help, Some("appearance.font"), |ui| {
            if !config.appearance.font.is_empty()
                && widgets::small_icon_button(ui, tokens, Icon::Revert, "Use the style's font").clicked()
            {
                config.appearance.font.clear();
            }
            self.font_picker(ui, tokens, config, &style_font);
        });
        // What the renderer had to say (a missing font, an override it ignored ...).
        for w in self.renders.main_warnings().to_vec() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint::icon(ui.painter(), r, Icon::Warning, tokens.warn);
                ui.add(egui::Label::new(RichText::new(w).font(font::caption()).color(tokens.text)).wrap());
            });
        }
        setting_row(
            ui,
            tokens,
            "Colour",
            "The main colour of the text and hands",
            Some("appearance.color"),
            |ui| {
                if let Some(c) = pickers::color_row(
                    ui,
                    tokens,
                    config.appearance.color,
                    style_color,
                    &mut self.ui.style.hex,
                ) {
                    config.appearance.color = c;
                }
            },
        );
        setting_row(ui, tokens, "Size", "", Some("appearance.scale"), |ui| {
            let range = *limits::SCALE.start()..=*limits::SCALE.end();
            widgets::slider_row(ui, tokens, &mut config.appearance.scale, range, 0.05, true, |v| {
                format!("{:.0} %", v * 100.0)
            });
        });
        setting_row(ui, tokens, "Opacity", "", Some("appearance.opacity"), |ui| {
            let range = *limits::OPACITY.start()..=*limits::OPACITY.end();
            widgets::slider_row(ui, tokens, &mut config.appearance.opacity, range, 0.05, false, |v| {
                format!("{:.0} %", v * 100.0)
            });
        });
    }

    fn font_picker(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config, style_font: &str) {
        let current = if config.appearance.font.is_empty() {
            format!("{style_font} (style)")
        } else {
            config.appearance.font.clone()
        };
        let width = ui.available_width().min(300.0);
        let button = pickers::combo_button(ui, tokens, &current, width);
        let popup_id = Id::unique("font-picker");
        let opened_now = button.clicked() && !egui::Popup::is_id_open(ui.ctx(), popup_id);
        let ppp = ui.ctx().pixels_per_point();
        let mut base = config.clone();
        base.appearance.font.clear();
        let basis = config_hash(&base);
        let mut chosen: Option<String> = None;
        let query = &mut self.ui.style.font_query;
        let renders = &mut self.renders;
        egui::Popup::from_toggle_button_response(&button)
            .id(popup_id)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(460.0)
            .frame(pickers::popup_frame(tokens))
            .show(|ui| {
                let search = widgets::search_field(ui, tokens, query, "Search fonts", 380.0);
                // Keep the keyboard in the search field until something else takes it.
                if opened_now || ui.memory(|m| m.focused().is_none()) {
                    search.request_focus();
                }
                ui.add_space(space::XS);
                let Some(all) = renders.fonts().map(<[crate::render::FontChoice]>::to_vec) else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        widgets::caption(ui, tokens, "Looking for fonts…");
                    });
                    return;
                };
                let mut list: Vec<(String, String)> = Vec::new();
                let typed = query.trim().to_owned();
                if !typed.is_empty() && !all.iter().any(|f| f.family.eq_ignore_ascii_case(&typed)) {
                    list.push((typed.clone(), format!("Use “{typed}”")));
                }
                list.extend(
                    all.iter()
                        .filter(|f| pickers::matches(query, &format!("{} {}", f.family, f.label)))
                        .map(|f| (f.family.clone(), f.label.clone())),
                );
                if search.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    chosen = list.first().map(|(f, _)| f.clone());
                }
                if all.is_empty() {
                    widgets::caption(
                        ui,
                        tokens,
                        "No font list is available. Type a family name and press Enter.",
                    );
                }
                let row_h = 46.0;
                let rows = list.len() + 1;
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    // A popup lays out small on its first frame; without this the
                    // list would fall back to egui's 64 pt minimum.
                    .min_scrolled_height((rows as f32 * row_h).min(360.0))
                    .show_rows(ui, row_h, list.len() + 1, |ui, range| {
                        for i in range {
                            let (family, label) = if i == 0 {
                                (String::new(), format!("{style_font} (the style's font)"))
                            } else {
                                list[i - 1].clone()
                            };
                            let selected = config.appearance.font == family;
                            let (rect, resp) = ui
                                .allocate_exact_size(vec2(ui.available_width(), row_h - 2.0), Sense::click());
                            resp.widget_info(|| {
                                WidgetInfo::selected(Role::ListBoxOption, true, selected, &label)
                            });
                            let p = ui.painter();
                            if selected {
                                p.rect_filled(rect, radius::CONTROL, tokens.accent_soft());
                            } else if resp.hovered() {
                                p.rect_filled(rect, radius::CONTROL, tokens.raised);
                            }
                            p.with_clip_rect(rect).text(
                                rect.left_center() + vec2(10.0, 0.0),
                                Align2::LEFT_CENTER,
                                &label,
                                font::body(),
                                tokens.text,
                            );
                            // The clock text in this font, rendered as the daemon would.
                            let mut sample = base.clone();
                            sample.appearance.font =
                                if family.is_empty() { String::new() } else { family.clone() };
                            sample.appearance.scale = 0.42;
                            sample.appearance.color = Some(pickers::from_color32(tokens.text));
                            sample.appearance.style_override = SAMPLE_OVERRIDE.parse().unwrap_or_default();
                            let kind = ThumbKind::Font(family.clone());
                            let slot = Rect::from_min_max(
                                pos2(rect.right() - 190.0, rect.top() + 3.0),
                                rect.max - vec2(8.0, 3.0),
                            );
                            if let Some(t) =
                                renders.thumb(kind, ppp, basis ^ u64::from(tokens.dark), || sample)
                            {
                                // Right-align the visible letters, not the transparent margin.
                                let c = t.content;
                                let fit = (slot.width() / c.width()).min(slot.height() / c.height()).min(1.0);
                                let min =
                                    pos2(slot.right() - c.max.x * fit, slot.center().y - c.center().y * fit);
                                let img = Rect::from_min_size(min, t.size * fit);
                                p.image(
                                    t.texture.id(),
                                    img,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            if resp.clicked() {
                                chosen = Some(family);
                            }
                        }
                    });
                if chosen.is_some() {
                    ui.close();
                }
            });
        if let Some(f) = chosen {
            config.appearance.font = f;
            self.ui.style.font_query.clear();
        }
    }

    fn advanced(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let st = &mut self.ui.style;
        let icon = if st.advanced_open { Icon::ChevronDown } else { Icon::ChevronRight };
        if widgets::button(ui, tokens, widgets::Kind::Quiet, Some(icon), "Advanced: override style keys")
            .clicked()
        {
            st.advanced_open = !st.advanced_open;
        }
        if !st.advanced_open {
            ui.add_space(space::L);
            return;
        }
        ui.add_space(space::XS);
        widgets::card(tokens).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::caption(
                ui,
                tokens,
                "Any key of the style file, merged over the chosen style ([appearance.override] in config.toml). \
                 For example: text.size = 56, or panel.radius = 4. See the custom styles guide for every key.",
            );
            ui.add_space(space::S);
            let edit = ui.add(
                egui::TextEdit::multiline(&mut st.override_text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(6)
                    .font(font::mono())
                    .margin(egui::Margin::symmetric(10, 8))
                    .hint_text("[text]\nsize = 56\n\n[panel]\nradius = 4"),
            )
            .accessible_name("Style overrides, as TOML");
            let style_table = self.registry.get(&config.appearance.style).map(|e| &e.table);
            if edit.changed() {
                match parse_override(&st.override_text, style_table) {
                    Ok(table) => {
                        st.override_error = None;
                        config.appearance.style_override = table;
                    }
                    Err(e) => st.override_error = Some(e),
                }
            }
            ui.add_space(space::XS);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                match &st.override_error {
                    None => {
                        paint::icon(ui.painter(), r, Icon::Check, tokens.good);
                        let n = config.appearance.style_override.len();
                        let text = if n == 0 { "No overrides.".to_owned() } else { "Valid, and showing in the preview.".to_owned() };
                        ui.label(RichText::new(text).font(font::caption()).color(tokens.text_dim));
                    }
                    Some(e) => {
                        paint::icon(ui.painter(), r, Icon::Warning, tokens.bad);
                        ui.add(egui::Label::new(RichText::new(e).font(font::caption()).color(tokens.bad)).wrap());
                    }
                }
            });
            for w in self.daemon.warnings.iter().filter(|w| w.contains("override")) {
                ui.label(RichText::new(w).font(font::caption()).color(tokens.warn));
            }
        });
        ui.add_space(space::XL);
    }
}

/// Strips effects so a font row shows just the letters.
const SAMPLE_OVERRIDE: &str = r#"
shadow = []
outline = { width = 0, color = "transparent" }
glow = { radius = 0, color = "transparent", strength = 0 }
text = { ghost = "transparent" }
panel = { fill = "transparent", padding = [2, 2], border = { width = 0, color = "transparent" }, shadow = [], blur_behind = false }
"#;

fn override_text(a: &Appearance) -> String {
    if a.style_override.is_empty() {
        String::new()
    } else {
        toml::to_string_pretty(&a.style_override).unwrap_or_default()
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// Paint `color` outside the rounded top corners of `rect`.
fn mask_top_corners(p: &egui::Painter, rect: Rect, r: f32, color: Color32) {
    for (corner, sx) in [(rect.left_top(), 1.0), (rect.right_top(), -1.0)] {
        let center = corner + vec2(sx * r, r);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, color);
        for i in 0..=10 {
            let t = i as f32 / 10.0 * std::f32::consts::FRAC_PI_2;
            let d = vec2(-sx * t.cos(), -t.sin());
            mesh.colored_vertex(center + d * r, color);
        }
        for i in 1..11u32 {
            mesh.add_triangle(0, i, i + 1);
        }
        p.add(egui::Shape::mesh(mesh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, tags: &[&str]) -> StyleInfo {
        StyleInfo {
            id: id.into(),
            name: id.to_uppercase(),
            description: format!("{id} style"),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            builtin: true,
        }
    }

    #[test]
    fn styles_filter_by_words_and_tag() {
        let styles = [
            info("neon", &["modern", "glow"]),
            info("lcd", &["classic", "retro"]),
            info("glass", &["modern"]),
        ];
        assert_eq!(filter_styles(&styles, "", None).len(), 3);
        assert_eq!(filter_styles(&styles, "", Some("modern")).len(), 2);
        assert_eq!(filter_styles(&styles, "glow", None)[0].id, "neon");
        assert!(filter_styles(&styles, "glass", Some("retro")).is_empty());
        assert_eq!(top_tags(&styles, 2), vec!["modern".to_owned(), "classic".to_owned()]);
    }

    #[test]
    fn the_font_sample_override_is_valid() {
        let glass = horalux_core::style::StyleRegistry::builtin();
        let table = glass.get("glass").map(|e| &e.table);
        parse_override(SAMPLE_OVERRIDE, table).unwrap();
    }

    #[test]
    fn overrides_are_checked_against_the_schema() {
        assert!(parse_override("text.size = 56", None).is_ok());
        assert!(parse_override("", None).unwrap().is_empty());
        assert!(parse_override("text = 5", None).is_err(), "a table expected");
        assert!(parse_override("[text\nsize = 1", None).is_err(), "syntax");
    }
}

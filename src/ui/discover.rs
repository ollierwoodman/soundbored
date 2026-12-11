//! Discover: find meme sounds (MyInstants), search YouTube, or paste a link
//! from YouTube, TikTok, X, Reddit… (yt-dlp).

use eframe::egui;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use egui::{RichText, Ui};

use super::app::SoundboredApp;
use super::jobs::{JobResult, Progress, TrimTarget, decode_for_preview, err_string, scan_download};
use super::pickers::{KeyPicker, MenuPopover};
use super::theme::{self, c, icon, pal};
use super::widgets::{self, Button, Tone};
use crate::audio::mixer::ClipPcm;
use crate::input::keys::Slot;
use crate::library::ClipSource;
use crate::sources::http;
use crate::sources::myinstants::{self, Instant, SearchPage};
use crate::sources::tools::{self, ToolPaths};
use crate::sources::ytdlp::{VideoResult, YtDlp};

const MEME_SUGGESTIONS: [&str; 8] = ["bruh", "vine boom", "airhorn", "sad violin", "emotional damage", "bonk", "oh no", "to be continued"];
const YT_SUGGESTIONS: [&str; 5] = ["metal pipe falling", "windows xp startup", "dial up internet", "minecraft villager", "among us"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Source {
    #[default]
    MyInstants,
    YtDlp,
}

/// Does this look like a link to grab audio from?
pub fn is_link(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www.") || t.contains("youtu.be/") || t.contains("youtube.com/")
}

#[derive(Default)]
pub struct BrowseState {
    pub source: Source,
    /// The one search box (also takes pasted links).
    pub query: String,
    // MyInstants
    pub mi_query: String,
    mi_searched: String,
    pub(super) mi_results: Vec<Instant>,
    mi_page: u32,
    mi_more: bool,
    pub(super) mi_busy: bool,
    pub(super) mi_error: Option<String>,
    // yt-dlp
    pub yt_query: String,
    yt_results: Vec<VideoResult>,
    yt_busy: bool,
    yt_error: Option<String>,
    pub download: Option<(String, Progress)>,
    tools_busy: Option<Progress>,
    tools_version: Option<String>,
    // shared
    previews: HashMap<String, Arc<ClipPcm>>,
    pub(super) previewing: HashSet<String>,
    pub(super) fetching: HashSet<String>,
    add_menu: MenuPopover,
    key_picker: KeyPicker,
    /// The result being put on a key, and the ▾ it came from.
    key_for: Option<Instant>,
    add_anchor: Option<egui::Rect>,
}

impl SoundboredApp {
    /// Show these meme-sound results without a network search (UI tests).
    #[doc(hidden)]
    pub fn test_meme_results(&mut self, titles: &[&str]) {
        self.browse.mi_results = titles
            .iter()
            .enumerate()
            .map(|(i, t)| Instant {
                id: None,
                title: (*t).to_owned(),
                audio_url: format!("https://example.invalid/{i}.mp3"),
                page_url: None,
            })
            .collect();
        self.browse.mi_more = false;
        self.browse.mi_busy = false;
    }

    pub(super) fn discover_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        widgets::page_header(ui, "Discover", Some("Meme sounds, YouTube, or any link"), |_| {});
        ui.add_space(12.0);
        let link = is_link(&self.browse.query);
        let mut submit = false;
        ui.horizontal(|ui| {
            let focus = self.take_search_focus();
            let hint = match self.browse.source {
                Source::MyInstants => "Search meme sounds, or paste a link",
                Source::YtDlp => "Search YouTube, or paste a link",
            };
            let r = widgets::search_field(ui, &mut self.browse.query, hint, "Search or paste a link", 380.0);
            if focus {
                r.request_focus();
            }
            submit |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            widgets::segmented(
                ui,
                &mut self.browse.source,
                &[(Source::MyInstants, "Meme sounds"), (Source::YtDlp, "YouTube")],
                "Search in",
            );
            let label = if link { "Get audio from link" } else { "Search" };
            let glyph = if link { icon::DOWNLOAD_SIMPLE } else { icon::MAGNIFYING_GLASS };
            submit |= Button::new(label).icon(glyph).primary().enabled(!self.browse.query.trim().is_empty()).show(ui).clicked();
        });
        widgets::live_region(ui, "discover_link", if link { "Link detected: the button now gets the audio from it." } else { "" }, false);
        if submit && !self.browse.query.trim().is_empty() {
            self.discover_submit();
        }
        ui.add_space(10.0);

        let tools_ready = self.tool_paths().ready();
        if (self.browse.source == Source::YtDlp || link) && !tools_ready {
            self.tools_setup_card(ui);
            ui.add_space(10.0);
        }
        if let Some((title, progress)) = self.browse.download.clone() {
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::DOWNLOAD_SIMPLE).color(c(pal(ui.ctx()).accent)));
                    ui.label(widgets::strong(format!("Getting audio: {title}"), theme::SMALL));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Button::new("Cancel").name("Cancel download").small().show(ui).clicked() {
                            progress.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
                widgets::progress(ui, progress.get(), ui.available_width(), &format!("Getting audio: {title}"));
            });
            ui.add_space(10.0);
        }

        match self.browse.source {
            Source::MyInstants => self.meme_results(ui),
            Source::YtDlp => self.youtube_results(ui),
        }
        self.add_popovers(&ctx);
    }

    /// Search, or get audio from a pasted link.
    fn discover_submit(&mut self) {
        let q = self.browse.query.trim().to_owned();
        if is_link(&q) {
            if self.tool_paths().ready() && self.browse.download.is_none() {
                self.start_download(q.clone(), q);
            }
            return;
        }
        match self.browse.source {
            Source::MyInstants => {
                self.browse.mi_query = q;
                self.mi_search(1);
            }
            Source::YtDlp => {
                if self.tool_paths().ready() {
                    self.browse.yt_query = q;
                    self.yt_search();
                }
            }
        }
    }

    fn suggestions(&mut self, ui: &mut Ui, items: &[&str]) {
        ui.horizontal_wrapped(|ui| {
            ui.label(widgets::secondary(ui, "Try:").size(theme::SMALL));
            for s in items {
                if widgets::filter_chip(ui, s, crate::palette::Rgb::hex(0x6E9BFF), false, &format!("Search for {s}")).clicked() {
                    self.browse.query = (*s).to_owned();
                    self.discover_submit();
                }
            }
        });
    }

    fn meme_results(&mut self, ui: &mut Ui) {
        if self.browse.mi_results.is_empty() && !self.browse.mi_busy {
            if let Some(e) = self.browse.mi_error.clone() {
                widgets::callout(ui, Tone::Warn, &e, None);
                ui.add_space(8.0);
            }
            self.suggestions(ui, &MEME_SUGGESTIONS);
            return;
        }
        let count = if self.browse.mi_busy {
            "Searching…".to_owned()
        } else {
            match self.browse.mi_results.len() {
                1 => "1 result from myinstants.com".to_owned(),
                n => format!("{n} results from myinstants.com"),
            }
        };
        ui.horizontal(|ui| {
            if self.browse.mi_busy {
                ui.add(egui::Spinner::new());
            }
            ui.label(widgets::dim(ui, &count).size(theme::SMALL));
            ui.label(widgets::dim(ui, "· previews play in your headphones only").size(theme::SMALL));
        });
        widgets::live_region(ui, "discover_count", &count, false);
        let results = self.browse.mi_results.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for r in &results {
                self.instant_row(ui, r);
            }
            if self.browse.mi_more && !results.is_empty() {
                ui.add_space(6.0);
                if Button::new("Load more").enabled(!self.browse.mi_busy).show(ui).clicked() {
                    self.mi_search(self.browse.mi_page + 1);
                }
            }
        });
    }

    fn instant_row(&mut self, ui: &mut Ui, r: &Instant) {
        let p = pal(ui.ctx());
        egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 4)).corner_radius(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let loading = self.browse.previewing.contains(&r.audio_url);
                if loading {
                    ui.add(egui::Spinner::new());
                } else {
                    let b = Button::icon_only(icon::PLAY, format!("Preview “{}”", r.title)).tooltip("Preview on headphones");
                    if b.show(ui).clicked() {
                        self.preview_web(&r.audio_url, "mp3");
                    }
                }
                ui.label(RichText::new(&r.title).color(c(p.text)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(clip) = self.library.find_by_url(&r.audio_url) {
                        let keys: Vec<String> =
                            self.config.board.slots_for(&clip.id).iter().map(|s| self.slot_labels[s.index()].clone()).collect();
                        let text = if keys.is_empty() { "Added".to_owned() } else { format!("Added · on {}", keys.join(" ")) };
                        ui.label(RichText::new(text).color(c(p.ok)).size(theme::SMALL));
                        widgets::status_mark(ui, Tone::Ok, "Added");
                        return;
                    }
                    if self.browse.fetching.contains(&r.audio_url) {
                        ui.add(egui::Spinner::new());
                        return;
                    }
                    let (add, caret) = widgets::split_button(
                        ui,
                        Button::new("Add").icon(icon::PLUS).name(format!("Add “{}” to library", r.title)),
                        format!("More ways to add “{}”", r.title),
                    );
                    if add.clicked() {
                        self.fetch_instant(r, None);
                    }
                    ui.ctx().accesskit_node_builder(caret.id, |n| n.set_expanded(self.browse.add_menu.is_open_for(&r.audio_url)));
                    if caret.clicked() {
                        self.browse.add_menu.open(r.audio_url.clone(), caret.rect, caret.id, ui.ctx().cumulative_frame_nr());
                        self.browse.key_for = Some(r.clone());
                        self.browse.add_anchor = Some(caret.rect);
                    }
                });
            });
        });
    }

    /// The Add ▾ menu and the key picker it can open.
    fn add_popovers(&mut self, ctx: &egui::Context) {
        let Some(r) = self.browse.key_for.clone() else { return };
        if self.browse.add_menu.open_for.is_some() {
            let label = format!("Ways to add “{}”", r.title);
            match self.browse.add_menu.show(ctx, &label, &[(icon::PLUS, "Add to library"), (icon::KEYBOARD, "Add to a key…")]) {
                Some(0) => {
                    self.fetch_instant(&r, None);
                    self.browse.key_for = None;
                }
                Some(1) => {
                    let anchor = self.browse.add_anchor.unwrap_or(egui::Rect::NOTHING);
                    self.browse.key_picker.open(
                        anchor,
                        egui::Id::unique("discover_add"),
                        ctx.cumulative_frame_nr(),
                        self.config.board.first_free(),
                    );
                }
                _ => {}
            }
        }
        if self.browse.key_picker.open {
            let labels = self.slot_labels.clone();
            let owner = |s: Slot| self.config.board.get(s).and_then(|id| self.library.get(id)).map(|c| c.name.clone());
            if let Some(slot) = self.browse.key_picker.show(ctx, &format!("Put “{}” on a key", r.title), &labels, owner) {
                self.fetch_instant(&r, Some(slot));
                self.browse.key_for = None;
            }
        } else if self.browse.add_menu.open_for.is_none() {
            self.browse.key_for = None;
        }
    }

    fn tools_setup_card(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let h = ui.label(widgets::strong("One-time setup for YouTube and links", theme::TITLE));
            h.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Heading, true, "One-time setup for YouTube and links"));
            ui.label(widgets::secondary(
                ui,
                "Searching YouTube and getting audio from links (YouTube, TikTok, X, Reddit…) uses two free tools, yt-dlp and Deno \
                 (about 65 MB, from their official GitHub releases).",
            ));
            ui.add_space(6.0);
            match &self.browse.tools_busy {
                Some(prog) => {
                    widgets::progress(ui, prog.get(), ui.available_width(), "Downloading yt-dlp and Deno");
                    ui.label(widgets::dim(ui, format!("Downloading… {:.0}%", prog.get() * 100.0)).size(theme::SMALL));
                }
                None => {
                    if Button::new("Download the tools").icon(icon::DOWNLOAD_SIMPLE).primary().show(ui).clicked() {
                        self.install_tools();
                    }
                }
            }
            let _ = p;
        });
    }

    fn youtube_results(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        if !self.tool_paths().ready() {
            return;
        }
        if let Some(e) = self.browse.yt_error.clone() {
            widgets::callout(ui, Tone::Warn, &e, None);
            ui.add_space(8.0);
        }
        if self.browse.yt_results.is_empty() && !self.browse.yt_busy {
            self.suggestions(ui, &YT_SUGGESTIONS);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    widgets::dim(ui, format!("yt-dlp {}", self.browse.tools_version.as_deref().unwrap_or("installed"))).size(theme::SMALL),
                );
                if self.browse.tools_busy.is_none() && Button::new("Update yt-dlp").ghost().small().show(ui).clicked() {
                    self.update_tools();
                }
            });
            return;
        }
        let count = if self.browse.yt_busy {
            "Searching YouTube…".to_owned()
        } else {
            match self.browse.yt_results.len() {
                1 => "1 result from YouTube".to_owned(),
                n => format!("{n} results from YouTube"),
            }
        };
        ui.horizontal(|ui| {
            if self.browse.yt_busy {
                ui.add(egui::Spinner::new());
            }
            ui.label(widgets::dim(ui, &count).size(theme::SMALL));
        });
        widgets::live_region(ui, "discover_yt_count", &count, false);
        let results = self.browse.yt_results.clone();
        let busy = self.browse.download.is_some();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for v in &results {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::YOUTUBE_LOGO).size(18.0).color(c(p.text_dim)));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&v.title).color(c(p.text)));
                            let mut meta = Vec::new();
                            if let Some(ch) = &v.channel {
                                meta.push(ch.clone());
                            }
                            if let Some(d) = v.duration_s {
                                meta.push(theme::fmt_duration((d * 1000.0) as u64));
                            }
                            ui.label(widgets::dim(ui, meta.join(" · ")).size(theme::SMALL));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = Button::new("Get audio")
                                .icon(icon::DOWNLOAD_SIMPLE)
                                .name(format!("Get audio from “{}”", v.title))
                                .enabled(!busy);
                            if b.show(ui).clicked() {
                                self.start_download(v.url.clone(), v.title.clone());
                            }
                        });
                    });
                });
            }
        });
    }

    pub(super) fn mi_search(&mut self, page: u32) {
        let query = self.browse.mi_query.trim().to_string();
        self.browse.mi_busy = true;
        self.browse.mi_error = None;
        self.jobs.spawn(move || JobResult::MyInstantsSearch { result: err_string(myinstants::search(&query, page)), query, page });
    }

    pub(super) fn fetch_instant(&mut self, r: &Instant, bind: Option<Slot>) {
        let url = r.audio_url.clone();
        let name = r.title.clone();
        self.browse.fetching.insert(url.clone());
        self.jobs.spawn(move || JobResult::Fetched { result: err_string(http::download(&url, http::MAX_CLIP_BYTES)), url, name, bind });
    }

    /// Download, decode and play a web clip on the headphones (cached).
    pub(super) fn preview_web(&mut self, url: &str, ext: &'static str) {
        if self.browse.previewing.contains(url) {
            return;
        }
        if let Some(pcm) = self.browse.previews.get(url) {
            self.core.preview(Arc::clone(pcm), 1.0);
            return;
        }
        let url = url.to_string();
        self.browse.previewing.insert(url.clone());
        self.jobs.spawn(move || JobResult::Preview {
            result: err_string(http::download(&url, http::MAX_CLIP_BYTES).and_then(|b| decode_for_preview(b, Some(ext)))),
            url,
        });
    }

    // ----- yt-dlp ---------------------------------------------------------

    fn tool_paths(&self) -> ToolPaths {
        ToolPaths::new(&self.paths.tools_dir)
    }

    fn install_tools(&mut self) {
        let progress = Progress::default();
        self.browse.tools_busy = Some(progress.clone());
        let tools = self.tool_paths();
        self.jobs.spawn(move || {
            let result = (|| {
                if !tools.ytdlp.exists() {
                    tools::install_ytdlp(&tools, &progress.fraction)?;
                }
                if !tools.deno.exists() {
                    tools::install_deno(&tools, &progress.fraction)?;
                }
                anyhow::Ok(())
            })();
            JobResult::ToolsInstalled(err_string(result))
        });
    }

    fn update_tools(&mut self) {
        self.browse.tools_busy = Some(Progress::default());
        let tools = self.tool_paths();
        self.jobs.spawn(move || JobResult::ToolsUpdated(err_string(YtDlp::new(tools).and_then(|y| y.update()))));
    }

    fn yt_search(&mut self) {
        let query = self.browse.yt_query.trim().to_string();
        self.browse.yt_busy = true;
        self.browse.yt_error = None;
        let tools = self.tool_paths();
        self.jobs.spawn(move || JobResult::YtSearch { result: err_string(YtDlp::new(tools).and_then(|y| y.search(&query, 15))) });
    }

    fn start_download(&mut self, url: String, title: String) {
        let progress = Progress::default();
        self.browse.download = Some((title.clone(), progress.clone()));
        let tools = self.tool_paths();
        let out_dir = self.paths.cache_dir.clone();
        let bind: Option<Slot> = None;
        self.jobs.spawn(move || {
            let result =
                YtDlp::new(tools).and_then(|y| y.download_audio(&url, &out_dir, &progress.fraction, &progress.cancel)).and_then(|d| {
                    let name = if d.title.is_empty() { title.clone() } else { d.title.clone() };
                    scan_download(&d).map(|source| (source, name))
                });
            match result {
                Ok((source, name)) => JobResult::ForTrim {
                    target: TrimTarget::New { name, source: ClipSource::YtDlp, url: Some(url), bind },
                    result: Ok(source),
                },
                Err(e) => JobResult::ForTrim {
                    target: TrimTarget::New { name: title, source: ClipSource::YtDlp, url: Some(url), bind },
                    result: Err(format!("{e:#}")),
                },
            }
        });
    }

    // ----- results ----------------------------------------------------------

    pub(super) fn on_browse_job(&mut self, job: JobResult) {
        match job {
            JobResult::MyInstantsSearch { query, page, result } => {
                self.browse.mi_busy = false;
                match result {
                    Ok(SearchPage::Results(mut items)) => {
                        if page == 1 || query != self.browse.mi_searched {
                            self.browse.mi_results.clear();
                        }
                        self.browse.mi_more = !items.is_empty();
                        self.browse.mi_results.append(&mut items);
                        self.browse.mi_page = page;
                        self.browse.mi_searched = query;
                    }
                    Ok(SearchPage::End) => {
                        if page == 1 {
                            self.browse.mi_results.clear();
                            self.browse.mi_error = Some(format!("No results for “{query}”."));
                        }
                        self.browse.mi_more = false;
                    }
                    Ok(SearchPage::Unavailable) => {
                        self.browse.mi_error =
                            Some("MyInstants didn't return results (it may be checking for bots). Try again in a minute.".into());
                    }
                    Err(e) => self.browse.mi_error = Some(e),
                }
            }
            JobResult::YtSearch { result } => {
                self.browse.yt_busy = false;
                match result {
                    Ok(r) => {
                        if r.is_empty() {
                            self.browse.yt_error = Some("No results.".into());
                        }
                        self.browse.yt_results = r;
                    }
                    Err(e) => self.browse.yt_error = Some(e),
                }
            }
            JobResult::Preview { url, result } => {
                self.browse.previewing.remove(&url);
                match result {
                    Ok(pcm) => {
                        self.core.preview(Arc::clone(&pcm), 1.0);
                        self.browse.previews.insert(url, pcm);
                    }
                    Err(e) => self.toast_err(format!("Preview failed: {e}")),
                }
            }
            JobResult::Fetched { url, name, bind, result } => {
                self.browse.fetching.remove(&url);
                match result {
                    Ok(bytes) => self.add_web_bytes(&bytes, url, name, ClipSource::MyInstants, bind),
                    Err(e) => self.toast_err(format!("Download failed: {e}")),
                }
            }
            JobResult::ToolsInstalled(result) => {
                self.browse.tools_busy = None;
                match result {
                    Ok(()) => {
                        self.toast("yt-dlp and Deno are ready");
                        self.refresh_tools_version();
                    }
                    Err(e) => self.toast_err(format!("Tool download failed: {e}")),
                }
            }
            JobResult::ToolsUpdated(result) => {
                self.browse.tools_busy = None;
                match result {
                    Ok(msg) => {
                        self.toast(msg);
                        self.refresh_tools_version();
                    }
                    Err(e) => self.toast_err(format!("Update failed: {e}")),
                }
            }
            JobResult::ClipLoaded { .. }
            | JobResult::ForTrim { .. }
            | JobResult::TrimPreview(_)
            | JobResult::ClipsSetup(_)
            | JobResult::CableProbe(_)
            | JobResult::UpdateChecked { .. }
            | JobResult::UpdateInstalled(_) => {}
        }
    }

    fn refresh_tools_version(&mut self) {
        self.browse.tools_version = YtDlp::new(self.tool_paths()).ok().and_then(|y| y.version());
    }
}

#[cfg(test)]
mod tests {
    use super::is_link;

    #[test]
    fn links_are_recognised() {
        assert!(is_link("https://www.youtube.com/watch?v=abc"));
        assert!(is_link("  youtu.be/abc "));
        assert!(is_link("www.tiktok.com/@x/video/1"));
        assert!(!is_link("vine boom"));
        assert!(!is_link("bruh.mp3"));
    }
}

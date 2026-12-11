//! System-tray icon and menu.

use eframe::egui;

use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::theme;

#[derive(Debug)]
pub enum TrayMsg {
    Show,
    OpenSettings,
    ToggleHotkeys,
    /// Pause/resume listening for player clips.
    ToggleListening,
    StopAll,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    pub rx: Receiver<TrayMsg>,
    hotkeys: CheckMenuItem,
    listening: CheckMenuItem,
}

impl Tray {
    /// Must be called on the main thread after the event loop exists.
    pub fn new(ctx: egui::Context, hotkeys_enabled: bool) -> anyhow::Result<Tray> {
        let show = MenuItem::new("Show soundbored", true, None);
        let settings = MenuItem::new("Settings…", true, None);
        let hotkeys = CheckMenuItem::new("Hotkeys enabled", true, hotkeys_enabled, None);
        let listening = CheckMenuItem::new("Listening for player clips", false, false, None);
        let stop = MenuItem::new("Stop all sounds", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &settings,
            &PredefinedMenuItem::separator(),
            &hotkeys,
            &listening,
            &stop,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let icon = Icon::from_rgba(theme::app_icon(32), 32, 32)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("soundbored")
            .with_icon(icon)
            .build()?;

        let (tx, rx) = crossbeam_channel::unbounded();
        let ids =
            (show.id().clone(), hotkeys.id().clone(), stop.id().clone(), quit.id().clone(), listening.id().clone(), settings.id().clone());
        let menu_tx: Sender<TrayMsg> = tx.clone();
        let menu_ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let msg = if e.id == ids.0 {
                TrayMsg::Show
            } else if e.id == ids.1 {
                TrayMsg::ToggleHotkeys
            } else if e.id == ids.2 {
                TrayMsg::StopAll
            } else if e.id == ids.3 {
                TrayMsg::Quit
            } else if e.id == ids.4 {
                TrayMsg::ToggleListening
            } else if e.id == ids.5 {
                TrayMsg::OpenSettings
            } else {
                return;
            };
            let _ = menu_tx.send(msg);
            menu_ctx.request_repaint();
        }) as Arc<dyn Fn(MenuEvent) + Send + Sync>));
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            let show = matches!(
                e,
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                    | TrayIconEvent::DoubleClick { .. }
            );
            if show {
                let _ = tx.send(TrayMsg::Show);
                ctx.request_repaint();
            }
        }));
        Ok(Tray { icon: tray, rx, hotkeys, listening })
    }

    pub fn set_tooltip(&self, text: &str) {
        if let Err(e) = self.icon.set_tooltip(Some(text)) {
            tracing::debug!("tray tooltip: {e}");
        }
    }

    pub fn set_hotkeys_checked(&self, on: bool) {
        self.hotkeys.set_checked(on);
    }

    /// `available`: player clips are turned on; `on`: not paused.
    pub fn set_listening(&self, available: bool, on: bool) {
        self.listening.set_enabled(available);
        self.listening.set_checked(available && on);
    }
}

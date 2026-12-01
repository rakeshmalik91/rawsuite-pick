use crossbeam_channel::{Receiver, unbounded};
use eframe::egui;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

enum TrayCommand {
    Restore,
    Exit,
}

pub(super) struct SystemTray {
    _icon: TrayIcon,
    commands: Receiver<TrayCommand>,
    hidden: bool,
}

impl SystemTray {
    pub(super) fn new(
        ctx: &egui::Context,
        icon_png: &[u8],
        app_title: &str,
    ) -> Result<Self, String> {
        let icon_data = eframe::icon_data::from_png_bytes(icon_png)
            .map_err(|error| format!("decode tray icon: {error}"))?;
        let icon = Icon::from_rgba(icon_data.rgba, icon_data.width, icon_data.height)
            .map_err(|error| format!("create tray icon: {error}"))?;

        let show_item = MenuItem::new(format!("Open {app_title}"), true, None);
        let separator = PredefinedMenuItem::separator();
        let exit_item = MenuItem::new("Exit", true, None);
        let menu = Menu::with_items(&[&show_item, &separator, &exit_item])
            .map_err(|error| format!("create tray menu: {error}"))?;
        let tray_icon = TrayIconBuilder::new()
            .with_tooltip(app_title)
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()
            .map_err(|error| format!("create system tray icon: {error}"))?;

        let (tx, commands) = unbounded();
        let ctx_for_menu = ctx.clone();
        let open_id = show_item.id().clone();
        let exit_id = exit_item.id().clone();
        let menu_tx = tx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
            let command = if event.id == open_id {
                Some(TrayCommand::Restore)
            } else if event.id == exit_id {
                Some(TrayCommand::Exit)
            } else {
                None
            };
            if let Some(command) = command {
                let _ = menu_tx.send(command);
                ctx_for_menu.request_repaint();
            }
        })));

        let tray_id = tray_icon.id().clone();
        let ctx_for_icon = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                id,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && id == tray_id
            {
                let _ = tx.send(TrayCommand::Restore);
                ctx_for_icon.request_repaint();
            }
        }));

        Ok(Self {
            _icon: tray_icon,
            commands,
            hidden: false,
        })
    }

    pub(super) fn update(&mut self, ctx: &egui::Context) {
        let mut restored = false;
        while let Ok(command) = self.commands.try_recv() {
            match command {
                TrayCommand::Restore => {
                    restore_window(ctx);
                    self.hidden = false;
                    restored = true;
                }
                TrayCommand::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }

        let minimized = ctx.input(|input| input.viewport().minimized.unwrap_or(false));
        if minimized && !self.hidden && !restored {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden = true;
        }
    }
}

fn restore_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

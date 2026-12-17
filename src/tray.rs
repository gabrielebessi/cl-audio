//! Menu bar item: left click opens the overlay, right click the menu (status, manual start/stop,
//! archive folder, Claude on/off, clients list, retry failed meetings).

use std::sync::mpsc::{Sender, channel};

use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::controller::{self, Command, Status};
use crate::overlay::Overlay;
use crate::{config, dialogs, notifications, pipeline, projects};

enum UserEvent {
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    Status(Status),
}

struct Items {
    status: MenuItem,
    start: MenuItem,
    stop: MenuItem,
    claude: CheckMenuItem,
    open: MenuItem,
    change_folder: MenuItem,
    edit_clients: MenuItem,
    sync_clients: MenuItem,
    retry: MenuItem,
    quit: MenuItem,
}

pub fn run() -> ! {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
        let _ = proxy.send_event(UserEvent::Menu(event));
    })));

    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(UserEvent::Tray(event));
    }));

    let (commands, receiver) = channel();
    let proxy = event_loop.create_proxy();
    let mut controller_thread = Some(std::thread::spawn(move || {
        let mut last = None;
        controller::run(receiver, |status| {
            if last != Some(status) {
                last = Some(status);
                let _ = proxy.send_event(UserEvent::Status(status));
            }
        });
    }));

    let items = Items {
        status: MenuItem::new("In attesa di una riunione Teams", false, None),
        start: MenuItem::new("Registra ora", true, None),
        stop: MenuItem::new("Ferma registrazione", false, None),
        open: MenuItem::new("Apri cartella riunioni", true, None),
        change_folder: MenuItem::new(folder_label(), true, None),
        claude: CheckMenuItem::new("Riassunto e attività con Claude", true, config::claude_analysis(), None),
        edit_clients: MenuItem::new("Modifica clienti e progetti…", true, None),
        sync_clients: MenuItem::new("Sincronizza clienti ora", true, None),
        retry: MenuItem::new("Rielabora registrazioni in sospeso", true, None),
        quit: MenuItem::new("Esci", true, None),
    };
    let mut tray: Option<TrayIcon> = None;
    let mut overlay: Option<Overlay> = None;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // On macOS the icon must be created once the loop is running.
            Event::NewEvents(StartCause::Init) => {
                notifications::setup();
                tray = Some(build_tray(&items));
                overlay = Overlay::new(target, commands.clone()).inspect_err(|err| crate::log(&format!("finestra delle attività non creata: {err:#}"))).ok();
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click { rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. })) => {
                if let Some(overlay) = &overlay {
                    overlay.toggle(rect.position.x + rect.size.width as f64 / 2.0, rect.position.y + rect.size.height as f64);
                }
            }
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } if overlay.as_ref().is_some_and(|o| o.id() == window_id) => {
                overlay.as_ref().unwrap().hide();
            }
            Event::UserEvent(UserEvent::Status(status)) => show_status(&items, tray.as_ref(), status),
            Event::UserEvent(UserEvent::Menu(event)) if handle_menu(&items, &event, &commands) => {
                // Wait until an ongoing recording is written to disk.
                if let Some(thread) = controller_thread.take() {
                    let _ = thread.join();
                }
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

fn build_tray(items: &Items) -> TrayIcon {
    let menu = Menu::new();
    let separator = PredefinedMenuItem::separator();
    menu.append_items(&[&items.status, &separator, &items.start, &items.stop, &items.open, &items.change_folder, &PredefinedMenuItem::separator(), &items.claude, &items.edit_clients, &items.sync_clients, &PredefinedMenuItem::separator(), &items.retry, &PredefinedMenuItem::separator(), &items.quit])
        .expect("menu");
    TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_icon(mascot(false)).with_tooltip(crate::APP_NAME).build().expect("icona menu bar")
}

/// The coloured mascot (assets/make_icon.py), with a red dot while recording.
fn mascot(recording: bool) -> Icon {
    const SIZE: u32 = 40;
    let rgba: &[u8] = if recording { include_bytes!("../assets/tray-recording.rgba") } else { include_bytes!("../assets/tray-idle.rgba") };
    // 40 px at scale 2: 20 pt, sharp on Retina.
    Icon::from_rgba_with_scale(rgba.to_vec(), SIZE, SIZE, 2.0).expect("icona barra dei menu")
}

fn show_status(items: &Items, tray: Option<&TrayIcon>, status: Status) {
    let recording = status == Status::Recording;
    items.status.set_text(if recording { "● Registrazione in corso" } else { "In attesa di una riunione Teams" });
    items.start.set_enabled(!recording);
    items.stop.set_enabled(recording);
    if let Some(tray) = tray {
        let _ = tray.set_icon(Some(mascot(recording)));
    }
}

/// Returns true when the user chose "Esci".
fn handle_menu(items: &Items, event: &MenuEvent, commands: &Sender<Command>) -> bool {
    let id = event.id();
    if id == items.start.id() {
        let _ = commands.send(Command::StartNow);
    } else if id == items.stop.id() {
        let _ = commands.send(Command::Stop);
    } else if id == items.open.id() {
        notifications::open_in_finder(&config::meetings_root());
    } else if id == items.change_folder.id() {
        change_folder(items);
    } else if id == items.claude.id() {
        if let Err(err) = config::set_claude_analysis(items.claude.is_checked()) {
            crate::log(&format!("impostazione Claude non salvata: {err:#}"));
        }
    } else if id == items.edit_clients.id() {
        projects::open_for_editing();
    } else if id == items.sync_clients.id() {
        projects::sync_now();
    } else if id == items.retry.id() {
        pipeline::retry_pending();
    } else if id == items.quit.id() {
        let _ = commands.send(Command::Quit);
        return true;
    }
    false
}

fn change_folder(items: &Items) {
    let Some(folder) = dialogs::choose_folder("Cartella in cui salvare le riunioni:", &config::meetings_root()) else {
        return;
    };
    match config::set_meetings_root(&folder) {
        Ok(()) => items.change_folder.set_text(folder_label()),
        Err(err) => crate::log(&format!("cartella riunioni non salvata: {err:#}")),
    }
}

/// "Cambia cartella… (~/Riunioni)": shows where meetings go now.
fn folder_label() -> String {
    let folder = config::meetings_root().to_string_lossy().into_owned();
    let home = std::env::var("HOME").unwrap_or_default();
    let short = folder.strip_prefix(&home).map_or(folder.clone(), |rest| format!("~{rest}"));
    format!("Cambia cartella… ({short})")
}

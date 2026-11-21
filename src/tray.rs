use crate::i18n::Language;
use eframe::egui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Sender, channel},
};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

#[derive(Clone, Copy)]
pub enum Action {
    Show,
    Toggle,
    Quit,
}
/// What the app tells the tray besides its language: whether the
/// services run, for the labels, the status line and the icon.
#[derive(Clone, Copy)]
pub enum TrayUpdate {
    Language(Language),
    Running(bool),
}
pub struct Tray {
    pub available: Arc<AtomicBool>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    _icon: TrayIcon,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    items: [MenuItem; 4],
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    icons: [Icon; 2],
    /// The last language and state applied, so a partial update can
    /// still refresh everything.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    state: std::sync::Mutex<(Language, bool)>,
    #[cfg(target_os = "linux")]
    stop: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    updates: Sender<TrayUpdate>,
    #[cfg(target_os = "linux")]
    task: Option<std::thread::JoinHandle<()>>,
}
/// The two tray icons: green when the services run, gray when they
/// do not, so the state is readable without opening the window.
fn state_icon(running: bool) -> Icon {
    let (fill, back) = if running {
        ([72u8, 211, 168, 255], [16, 48, 38, 255])
    } else {
        ([150, 150, 150, 255], [40, 40, 40, 255])
    };
    let mut pixels = vec![0u8; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let i = (y * 32 + x) * 4;
            let bright = (7..25).contains(&x) && (7..25).contains(&y);
            pixels[i..i + 4].copy_from_slice(if bright { &fill } else { &back });
        }
    }
    Icon::from_rgba(pixels, 32, 32).unwrap_or_else(|_| unreachable!("32×32 RGBA is valid"))
}
fn status_text(language: Language, running: bool) -> String {
    if running {
        language
            .text("● Services actifs", "● Services running")
            .to_owned()
    } else {
        language
            .text("● Services arrêtés", "● Services stopped")
            .to_owned()
    }
}
fn toggle_text(language: Language, running: bool) -> String {
    if running {
        language
            .text("Arrêter DNS + HTTP", "Stop DNS + HTTP")
            .to_owned()
    } else {
        language
            .text("Démarrer DNS + HTTP", "Start DNS + HTTP")
            .to_owned()
    }
}
fn create(
    ctx: egui::Context,
    tx: Sender<Action>,
    language: Language,
    running: bool,
) -> Result<(TrayIcon, [MenuItem; 4], [Icon; 2]), String> {
    let menu = Menu::new();
    // A non-clickable status line first: the state reads without
    // opening anything.
    let status = MenuItem::new(status_text(language, running), false, None);
    let show = MenuItem::new(
        language.text("Ouvrir NX2 Station", "Open NX2 Station"),
        true,
        None,
    );
    // The toggle names what a click will do, not both options.
    let toggle = MenuItem::new(toggle_text(language, running), true, None);
    let quit = MenuItem::new(
        language.text("Quitter NX2 Station", "Quit NX2 Station"),
        true,
        None,
    );
    menu.append_items(&[&status, &show, &toggle, &quit])
        .map_err(|e| e.to_string())?;
    let show_id = show.id().clone();
    let toggle_id = toggle.id().clone();
    let quit_id = quit.id().clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let action = if event.id == show_id {
            Action::Show
        } else if event.id == toggle_id {
            Action::Toggle
        } else if event.id == quit_id {
            Action::Quit
        } else {
            return;
        };
        let _ = tx.send(action);
        // Wake the native loop, including while the main window is hidden.
        ctx.request_repaint();
    }));
    let icons = [state_icon(true), state_icon(false)];
    let tooltip = if running {
        language.text(
            "NX2 Station — services actifs",
            "NX2 Station — services running",
        )
    } else {
        language.text(
            "NX2 Station — services arrêtés",
            "NX2 Station — services stopped",
        )
    };
    let icon = TrayIconBuilder::new()
        .with_tooltip(tooltip)
        .with_icon(icons[usize::from(!running)].clone())
        .with_menu(Box::new(menu))
        .build()
        .map_err(|e| e.to_string())?;
    Ok((icon, [status, show, toggle, quit], icons))
}
fn update_items(items: &[MenuItem; 4], language: Language, running: bool) {
    items[0].set_text(status_text(language, running));
    items[2].set_text(toggle_text(language, running));
}
impl Tray {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn start(
        ctx: egui::Context,
        tx: Sender<Action>,
        language: Language,
    ) -> Result<Self, String> {
        let (icon, items, icons) = create(ctx, tx, language, false)?;
        Ok(Self {
            _icon: icon,
            items,
            icons,
            state: std::sync::Mutex::new((language, false)),
            available: Arc::new(AtomicBool::new(true)),
        })
    }
    #[cfg(target_os = "linux")]
    pub fn start(
        ctx: egui::Context,
        tx: Sender<Action>,
        language: Language,
    ) -> Result<Self, String> {
        use std::{sync::mpsc, thread, time::Duration};
        let available = Arc::new(AtomicBool::new(false));
        let ready = available.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let (status_tx, status_rx) = mpsc::sync_channel(1);
        let (updates, update_rx) = channel();
        let task=thread::Builder::new().name("nx2station-tray".into()).spawn(move || {
            if let Err(e)=gtk::init(){let _=status_tx.send(Err(e.to_string()));return;}
            if !watcher_available(){let _=status_tx.send(Err("Zone de notification indisponible : activer AppIndicator/StatusNotifier sur le bureau et installer gdbus.".into()));return;}
            let (icon, items, icons)=match create(ctx.clone(),tx,language,false){Ok(i)=>i,Err(e)=>{let _=status_tx.send(Err(e));return;}};
            ready.store(true,Ordering::Relaxed);
            if status_tx.send(Ok(())).is_err(){return;}
            // The gtk loop is single-threaded: the icon instance lives
            // here, and the timeout applies whatever the app sent.
            let mut running = false;
            let mut ticks=0;
            gtk::glib::timeout_add_local(Duration::from_millis(200),move || {
                if stopped.load(Ordering::Relaxed){gtk::main_quit();return gtk::glib::ControlFlow::Break;}
                while let Ok(update) = update_rx.try_recv() {
                    match update {
                        TrayUpdate::Language(language) => update_items(&items, language, running),
                        TrayUpdate::Running(is_running) => {
                            running = is_running;
                            update_items(&items, language, running);
                            let _ = icon.set_icon(Some(icons[usize::from(!is_running)].clone()));
                            let tooltip = if is_running {
                                language.text("NX2 Station — services actifs", "NX2 Station — services running")
                            } else {
                                language.text("NX2 Station — services arrêtés", "NX2 Station — services stopped")
                            };
                            let _ = icon.set_tooltip(Some(tooltip));
                        }
                    }
                }
                ticks+=1;
                if ticks%10==0 {
                    let supported=watcher_available();
                    if ready.swap(supported,Ordering::Relaxed)&&!supported {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));ctx.request_repaint();
                    }
                }
                gtk::glib::ControlFlow::Continue
            });
            gtk::main();
        }).map_err(|e|e.to_string())?;
        match status_rx.recv_timeout(Duration::from_secs(4)) {
            Ok(Ok(())) => Ok(Self {
                available,
                stop,
                updates,
                task: Some(task),
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = task.join();
                Err(e)
            }
            Err(e) => {
                stop.store(true, Ordering::Relaxed);
                Err(format!("Notification : {e}"))
            }
        }
    }
    pub fn set_language(&self, language: Language) {
        self.send(TrayUpdate::Language(language));
    }
    /// Reflect the service state in the labels, the status line and
    /// the icon; ignored when nothing changed.
    pub fn set_running(&self, running: bool) {
        self.send(TrayUpdate::Running(running));
    }
    fn send(&self, update: TrayUpdate) {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            match update {
                TrayUpdate::Language(language) => state.0 = language,
                TrayUpdate::Running(running) => state.1 = running,
            }
            let (language, running) = *state;
            drop(state);
            update_items(&self.items, language, running);
            let _ = self
                ._icon
                .set_icon(Some(self.icons[usize::from(!running)].clone()));
            let tooltip = if running {
                language.text(
                    "NX2 Station — services actifs",
                    "NX2 Station — services running",
                )
            } else {
                language.text(
                    "NX2 Station — services arrêtés",
                    "NX2 Station — services stopped",
                )
            };
            let _ = self._icon.set_tooltip(Some(tooltip));
        }
        #[cfg(target_os = "linux")]
        if self.updates.send(update).is_err() {
            self.available.store(false, Ordering::Relaxed);
        }
    }
    pub fn can_hide(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }
}

#[cfg(target_os = "linux")]
impl Drop for Tray {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

#[cfg(target_os = "linux")]
fn watcher_available() -> bool {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let mut child = match Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.kde.StatusNotifierWatcher",
            "--object-path",
            "/StatusNotifierWatcher",
            "--method",
            "org.freedesktop.DBus.Properties.Get",
            "org.kde.StatusNotifierWatcher",
            "IsStatusNotifierHostRegistered",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return false;
                }
                let mut text = String::new();
                if let Some(out) = child.stdout.take() {
                    let _ = out.take(128).read_to_string(&mut text);
                }
                return nx2_station::notification::host_registered(&text);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

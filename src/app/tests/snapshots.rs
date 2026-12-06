//! Pictures of the interface in its main states, in both themes, for a
//! visual review. Ignored by default; run on demand with
//!
//! ```text
//! cargo test --features desktop ui_snapshots -- --ignored
//! ```
//!
//! and look at `target/ui-snapshots/*.png`. The frames are painted by
//! a small CPU rasteriser over egui's own tessellation, so nothing
//! here needs a GPU, a display or one more dependency.

use super::*;
use crate::ui::theme::ThemeChoice;
use std::collections::HashMap;
use std::io::Write as _;

/// One texture egui asked for: the font atlas, mostly.
struct Texture {
    size: [usize; 2],
    pixels: Vec<egui::Color32>,
}
impl Texture {
    /// Bilinear sample at a normalised position, premultiplied, 0..=1.
    fn sample(&self, uv: egui::Pos2) -> [f32; 4] {
        let [w, h] = self.size;
        let x = (uv.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let y = (uv.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let texel = |x: usize, y: usize| {
            let c = self.pixels[y * w + x];
            [c.r(), c.g(), c.b(), c.a()].map(|v| f32::from(v) / 255.0)
        };
        let (a, b, c, d) = (texel(x0, y0), texel(x1, y0), texel(x0, y1), texel(x1, y1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// Drives one context frame by frame and keeps every texture it
/// uploads, so the last frame can be painted.
struct Snapper {
    ctx: egui::Context,
    /// Size of the picture, in pixels.
    size: [usize; 2],
    zoom: f32,
    /// The clock handed to egui: it jumps ahead every frame, so the
    /// dialogs' fade-in is over when the picture is taken.
    time: f64,
    textures: HashMap<egui::TextureId, Texture>,
    /// Input handed to the next frame only, such as a scroll.
    events: Vec<egui::Event>,
}
impl Snapper {
    fn new(theme: ThemeChoice, zoom: f32, size: [usize; 2]) -> Self {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_appearance(&ctx, theme, zoom);
        crate::ui::theme::install_fonts(&ctx);
        // The scripts Inter lacks come from the system, as in the app.
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
        Self {
            ctx,
            size,
            zoom,
            time: 0.0,
            textures: HashMap::new(),
            events: Vec::new(),
        }
    }
    fn frame(&mut self, app: &mut App) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        self.frame_with(|root| app.ui(root, &mut frame))
    }
    /// One frame of whatever `paint` draws on the root `Ui`.
    fn frame_with(&mut self, paint: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(self.size[0] as f32, self.size[1] as f32) / self.zoom,
            )),
            time: Some(self.time),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        self.time += 0.5;
        let mut output = self.ctx.run_ui(input, paint);
        let deltas = output
            .textures_delta
            .set
            .iter()
            .flat_map(|(id, deltas)| deltas.iter().map(move |delta| (id, delta)));
        for (id, delta) in deltas {
            let egui::ImageData::Color(image) = &delta.image;
            match delta.pos {
                None => {
                    self.textures.insert(
                        *id,
                        Texture {
                            size: image.size,
                            pixels: image.pixels.clone(),
                        },
                    );
                }
                Some([left, top]) => {
                    let texture = self.textures.get_mut(id).expect("patch of a known texture");
                    for row in 0..image.size[1] {
                        let from = row * image.size[0];
                        let to = (top + row) * texture.size[0] + left;
                        texture.pixels[to..to + image.size[0]]
                            .copy_from_slice(&image.pixels[from..from + image.size[0]]);
                    }
                }
            }
        }
        // Every delta is applied above: egui insists on being told.
        output.textures_delta.clear();
        output
    }
    /// Settle the layout over a few frames, then paint the last one
    /// into `target/ui-snapshots/<name>.png`.
    fn save(&mut self, app: &mut App, name: &str) {
        let mut frame = eframe::Frame::_new_kittest();
        self.save_with(name, |root| app.ui(root, &mut frame));
    }
    /// [`Self::save`] for whatever `paint` draws on the root `Ui`.
    fn save_with(&mut self, name: &str, mut paint: impl FnMut(&mut egui::Ui)) {
        for _ in 0..4 {
            self.frame_with(&mut paint);
        }
        let output = self.frame_with(&mut paint);
        let scale = output.pixels_per_point;
        let primitives = self.ctx.tessellate(output.shapes, scale);
        let [width, height] = self.size;
        let mut canvas = vec![[0.0_f32, 0.0, 0.0, 1.0]; width * height];
        for clipped in &primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else {
                continue;
            };
            let Some(texture) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            let clip = clipped.clip_rect * scale;
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|index| mesh.vertices[index as usize]);
                fill_triangle(
                    &mut canvas,
                    [width, height],
                    clip,
                    scale,
                    [a, b, c],
                    texture,
                );
            }
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ui-snapshots");
        std::fs::create_dir_all(&dir).unwrap();
        write_png(&dir.join(format!("{name}.png")), [width, height], &canvas);
    }
}

/// Paint one textured, vertex-coloured triangle over the canvas, the
/// way egui's own back ends do: premultiplied colours, blended in
/// gamma space.
fn fill_triangle(
    canvas: &mut [[f32; 4]],
    [width, height]: [usize; 2],
    clip: egui::Rect,
    scale: f32,
    vertices: [egui::epaint::Vertex; 3],
    texture: &Texture,
) {
    let p = vertices.map(|v| v.pos * scale);
    let min_x = p
        .iter()
        .map(|p| p.x)
        .fold(f32::MAX, f32::min)
        .max(clip.min.x)
        .max(0.0);
    let max_x = p
        .iter()
        .map(|p| p.x)
        .fold(f32::MIN, f32::max)
        .min(clip.max.x)
        .min(width as f32);
    let min_y = p
        .iter()
        .map(|p| p.y)
        .fold(f32::MAX, f32::min)
        .max(clip.min.y)
        .max(0.0);
    let max_y = p
        .iter()
        .map(|p| p.y)
        .fold(f32::MIN, f32::max)
        .min(clip.max.y)
        .min(height as f32);
    if min_x >= max_x || min_y >= max_y {
        return;
    }
    let colors = vertices.map(|v| {
        [v.color.r(), v.color.g(), v.color.b(), v.color.a()].map(|c| f32::from(c) / 255.0)
    });
    // A pixel is covered when its centre is: rounding the bounds to
    // the nearest centre keeps neighbouring triangles from overlapping.
    for y in (min_y - 0.5).ceil() as usize..((max_y - 0.5).ceil() as usize).min(height) {
        for x in (min_x - 0.5).ceil() as usize..((max_x - 0.5).ceil() as usize).min(width) {
            // Edge functions in f64: the hairline triangles of a long
            // separator are too thin for f32.
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let q = p.map(|p| (f64::from(p.x), f64::from(p.y)));
            let edge =
                |a: (f64, f64), b: (f64, f64)| (a.0 - px) * (b.1 - py) - (b.0 - px) * (a.1 - py);
            let (e0, e1, e2) = (edge(q[1], q[2]), edge(q[2], q[0]), edge(q[0], q[1]));
            let total = e0 + e1 + e2;
            if total.abs() < 1e-12 {
                continue;
            }
            let (w0, w1, w2) = (e0 / total, e1 / total, e2 / total);
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let (w0, w1, w2) = (w0 as f32, w1 as f32, w2 as f32);
            let uv = egui::pos2(
                vertices[0].uv.x * w0 + vertices[1].uv.x * w1 + vertices[2].uv.x * w2,
                vertices[0].uv.y * w0 + vertices[1].uv.y * w1 + vertices[2].uv.y * w2,
            );
            let texel = texture.sample(uv);
            let source: [f32; 4] = std::array::from_fn(|i| {
                (colors[0][i] * w0 + colors[1][i] * w1 + colors[2][i] * w2) * texel[i]
            });
            let pixel = &mut canvas[y * width + x];
            for i in 0..4 {
                pixel[i] = source[i] + pixel[i] * (1.0 - source[3]);
            }
        }
    }
}

/// A minimal PNG writer over flate2, which the project already ships.
fn write_png(path: &Path, [width, height]: [usize; 2], canvas: &[[f32; 4]]) {
    let mut raw = Vec::with_capacity(height * (width * 3 + 1));
    for row in canvas.chunks_exact(width) {
        raw.push(0);
        for pixel in row {
            raw.extend(
                pixel[..3]
                    .iter()
                    .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8),
            );
        }
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(&raw).unwrap();
    let data = zlib.finish().unwrap();
    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    // 8 bits per channel, RGB, no interlacing.
    header.extend([8, 2, 0, 0, 0]);
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in [(b"IHDR", &header), (b"IDAT", &data), (b"IEND", &Vec::new())] {
        file.extend((body.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(body);
        file.extend(kind);
        file.extend(body);
        file.extend(crc.sum().to_be_bytes());
    }
    std::fs::write(path, file).unwrap();
}

/// An app on a believable network: one real interface, its address
/// already chosen.
fn staged(runner: Arc<FakeRunner>) -> App {
    let (mut app, _) = fake_app(runner);
    let ip = Ipv4Addr::new(192, 168, 1, 27);
    app.local_ips = vec![("eno1".to_owned(), ip)];
    app.answer = ip.to_string();
    app.config.answer = ip;
    app
}
/// Running services and a table that shows every kind of row.
fn populate(app: &mut App) {
    let network = Config {
        listen: Ipv4Addr::LOCALHOST,
        dns_port: 0,
        http_port: 0,
        ..app.config.clone()
    };
    app.server = Some(Server::start(network, app.history.clone(), None).unwrap());
    for _ in 0..12 {
        push(
            app,
            20,
            4000,
            Category::DnsRefused,
            "telemetry.example.net",
            "REFUSED",
        );
    }
    for _ in 0..40 {
        push(
            app,
            20,
            4000,
            Category::DnsSuccess,
            "conntest.nintendowifi.net",
            "NOERROR",
        );
    }
    push(app, 20, 4000, Category::Http, "/", "200");
    push(app, 20, 4000, Category::Banned, "ads.example.com", "Banni");
    push(
        app,
        20,
        4000,
        Category::Other,
        "broken.example",
        "Paquet DNS invalide",
    );
    push(
        app,
        45,
        4000,
        Category::DnsSuccess,
        "ctest.cdn.nintendo.net",
        "NOERROR",
    );
    // Naming and adding save the settings: give them a scratch home.
    app.path = Some(std::env::temp_dir().join("nx2-snapshots/settings.json"));
    app.set_name(Ipv4Addr::new(192, 168, 1, 20), "Switch salon");
    app.new_device = "192.168.1.31".into();
    app.add_device().unwrap();
    let mut other = Entry::device(
        SocketAddr::from(([192, 168, 1, 99], 4000)),
        Category::DnsRefused,
        "DNS UDP",
        "x.example",
        "A",
        "REFUSED",
    );
    other.source = Source::Overflow;
    app.history.push(other);
    app.history
        .push(Entry::server("DNS TCP", "Connexion interrompue"));
}

/// The main window and a dialog in every translated language, to
/// check the fonts, the shaping and what the longer texts do to the
/// layout.
#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn language_snapshots() {
    for language in Language::ALL {
        if matches!(language, Language::En | Language::Fr) {
            continue;
        }
        for (name, dialog) in [("main", false), ("close", true)] {
            let runner = Arc::new(FakeRunner::default());
            let mut app = staged(runner);
            app.language = language;
            app.language_override = Some(language);
            app.theme = ThemeChoice::Dark;
            let mut snapper = Snapper::new(ThemeChoice::Dark, 1.0, [1000, 650]);
            snapper.frame(&mut app);
            if dialog {
                populate(&mut app);
                app.close_asking = true;
            }
            snapper.save(&mut app, &format!("lang-{}-{name}", language.code()));
        }
    }
}

/// The mark in both states, at the tray size and enlarged, on the two
/// kinds of panel it will sit on.
#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn logo_snapshots() {
    let (cell, pad) = (256_usize, 32_usize);
    let width = (cell + pad) * 4 + pad;
    let height = cell + pad * 2;
    let mut canvas = vec![[0.0_f32; 4]; width * height];
    for (column, (size, running)) in [(256, true), (256, false), (32, true), (32, false)]
        .into_iter()
        .enumerate()
    {
        // Light panel behind the left pair of each size, dark behind
        // the other, to judge the badge on both.
        let shade = if column % 2 == 0 { 0.93 } else { 0.12 };
        let left = pad + column * (cell + pad);
        for y in 0..height {
            for x in left - pad / 2..left + cell + pad / 2 {
                canvas[y * width + x] = [shade, shade, shade, 1.0];
            }
        }
        let picture = crate::logo::render(size, running);
        let offset = (cell - size as usize) / 2;
        for y in 0..size as usize {
            for x in 0..size as usize {
                let i = (y * size as usize + x) * 4;
                let alpha = f32::from(picture.rgba[i + 3]) / 255.0;
                let target = &mut canvas[(pad + offset + y) * width + left + offset + x];
                for (slot, byte) in target.iter_mut().zip(&picture.rgba[i..i + 3]) {
                    let value = f32::from(*byte) / 255.0;
                    *slot = value * alpha + *slot * (1.0 - alpha);
                }
            }
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ui-snapshots");
    std::fs::create_dir_all(&dir).unwrap();
    write_png(&dir.join("logo.png"), [width, height], &canvas);
}

/// The assistant open on the page of the primary DNS step, in the
/// automatic mode, on Wi-Fi.
fn tuto_step(app: &mut App) {
    tuto_step_on(app, crate::app::tuto::steps::Link::Wifi, "dnsPrimary");
}

/// The assistant open on the page of step `id`, in the automatic mode,
/// on `link`.
fn tuto_step_on(app: &mut App, link: crate::app::tuto::steps::Link, id: &str) {
    use crate::app::tuto::steps::{self, Mode};
    app.open_tuto();
    let wizard = app.tuto.as_mut().unwrap();
    wizard.set_mode(Mode::Auto);
    wizard.set_link(link);
    wizard.page = 2 + steps::steps_for(Mode::Auto, link)
        .iter()
        .position(|step| step.id == id)
        .unwrap();
}

#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn ui_snapshots() {
    type Stage = fn(&mut App, &Arc<FakeRunner>, &egui::Context);
    let stages: [(&str, [usize; 2], Stage); 23] = [
        ("1-empty", [1000, 650], |_, _, _| {}),
        ("2-running", [1000, 650], |app, _, _| populate(app)),
        ("3-advanced-error", [1000, 650], |app, _, _| {
            app.advanced_open = true;
            app.listen = "300.1.1.1".into();
            app.listen_error = Some("Adresse d'écoute IPv4 invalide.".into());
            app.override_edit = "9.9.9.9".into();
        }),
        ("4-banner-toast", [1000, 650], |app, _, _| {
            app.service_failed = true;
            app.error = Some(
                "Les services se sont arrêtés. Consulter la ligne « serveur » avant de redémarrer."
                    .into(),
            );
            app.notice = Some(
                "NX2 Station continue dans la zone de notification ; les services restent actifs."
                    .into(),
            );
            app.toast = Some(crate::ui::Toast::with_action(
                "Règle retirée.",
                Some("Annuler"),
            ));
        }),
        ("5a-rules", [1000, 650], |app, _, _| {
            *app.dns_rules.write().unwrap() = vec![
                DnsRule {
                    pattern: "example.net".into(),
                    subdomains: true,
                },
                DnsRule {
                    pattern: "*.example.com".into(),
                    subdomains: false,
                },
                DnsRule {
                    pattern: "api.example.org".into(),
                    subdomains: false,
                },
            ];
            *app.banned.write().unwrap() =
                ["ads.example.com", "*.tracker.example", "telemetry.example"]
                    .map(|pattern| DnsRule {
                        pattern: pattern.into(),
                        subdomains: false,
                    })
                    .to_vec();
            app.rules_open = true;
            app.ban_open = true;
            app.rules_add.text = "pas un domaine".into();
            app.rules_error = Some("Règle DNS invalide.".into());
        }),
        ("5b-settings", [1000, 650], |app, _, _| {
            app.settings_open = true;
            app.path = Some(std::env::temp_dir().join("nx2-snapshots/settings.json"));
        }),
        ("5c-add-device", [1000, 650], |app, _, _| {
            app.add_open = true;
            app.new_device = "192.168.1".into();
            app.add_error = Some("Adresse IPv4 invalide.".into());
        }),
        ("5d-close-question", [1000, 650], |app, _, _| {
            populate(app);
            app.close_asking = true;
        }),
        ("5e-hidden-domains", [1000, 650], |app, _, _| {
            app.hidden.banned = true;
            app.hide_domain_unsaved("telemetry.example.net");
            app.hide_domain_unsaved("*.tracker.example");
            app.open_hidden_dialog(None);
        }),
        ("6-traffic", [1000, 650], |app, _, ctx| {
            populate(app);
            app.hidden.banned = true;
            app.open_traffic(ctx, Source::Device(Ipv4Addr::new(192, 168, 1, 20).into()));
        }),
        ("7-minimum-console", [720, 480], |app, runner, _| {
            populate(app);
            runner.set_status(Status::Running {
                script: "Sauvegarde".into(),
                ip: Ipv4Addr::new(192, 168, 1, 20),
            });
            runner.set_console(vec![
                Line {
                    stream: Stream::Status,
                    text: "Préparation de l'environnement…".into(),
                },
                Line {
                    stream: Stream::Out,
                    text: "Connexion à 192.168.1.20".into(),
                },
                Line {
                    stream: Stream::Err,
                    text: "avertissement : délai dépassé, nouvelle tentative".into(),
                },
            ]);
        }),
        ("8-english-empty", [1000, 650], |app, _, _| {
            app.language = Language::En;
            app.language_override = Some(Language::En);
        }),
        ("9a-tuto-connection", [1000, 650], |app, _, _| {
            app.open_tuto()
        }),
        ("9b-tuto-mode", [1000, 650], |app, _, _| {
            app.open_tuto();
            app.tuto.as_mut().unwrap().page = 1;
        }),
        ("9c-tuto-step", [1000, 650], |app, _, _| tuto_step(app)),
        ("9d-tuto-end", [1000, 650], |app, _, _| {
            app.open_tuto();
            let wizard = app.tuto.as_mut().unwrap();
            wizard.page = wizard.pages() - 1;
        }),
        ("9e-tuto-step-english", [1000, 650], |app, _, _| {
            app.language = Language::En;
            app.language_override = Some(Language::En);
            tuto_step(app);
        }),
        ("9f-tuto-step-narrow", [720, 650], |app, _, _| {
            tuto_step(app)
        }),
        ("9g-tuto-step-minimum", [720, 480], |app, _, _| {
            tuto_step(app)
        }),
        ("9h-tuto-step-wired", [1000, 650], |app, _, _| {
            tuto_step_on(app, crate::app::tuto::steps::Link::Wired, "wired")
        }),
        ("9i-tuto-step-german", [1000, 650], |app, _, _| {
            app.language = Language::De;
            app.language_override = Some(Language::De);
            tuto_step_on(app, crate::app::tuto::steps::Link::Wifi, "dnsMode")
        }),
        ("9j-tuto-step-spanish", [1000, 650], |app, _, _| {
            app.language = Language::Es;
            app.language_override = Some(Language::Es);
            tuto_step_on(app, crate::app::tuto::steps::Link::Wifi, "dnsMode")
        }),
        ("9k-tuto-step-chinese", [1000, 650], |app, _, _| {
            app.language = Language::Zh;
            app.language_override = Some(Language::Zh);
            tuto_step_on(app, crate::app::tuto::steps::Link::Wifi, "dnsMode")
        }),
    ];
    for (theme, theme_name) in [(ThemeChoice::Dark, "dark"), (ThemeChoice::Light, "light")] {
        for (name, size, stage) in stages {
            // The crowded states are also checked at the largest text.
            let zooms: &[f32] = if matches!(name, "2-running" | "5b-settings" | "6-traffic") {
                &[1.0, 1.5]
            } else {
                &[1.0]
            };
            for &zoom in zooms {
                let runner = Arc::new(FakeRunner::default());
                let mut app = staged(runner.clone());
                app.theme = theme;
                app.zoom = zoom;
                let mut snapper = Snapper::new(theme, zoom, size);
                // One frame first: the stages may need a live context.
                snapper.frame(&mut app);
                stage(&mut app, &runner, &snapper.ctx);
                let percent = (zoom * 100.0) as u32;
                snapper.save(&mut app, &format!("{name}-{theme_name}-{percent}"));
            }
        }
    }
}

/// Every console screen of the setup assistant, at the size of the
/// console's layout grid: each step of a link in a mode that shows it, the
/// offline mode first as it shows nearly all of them. The Wi-Fi steps are
/// `tuto-<id>`, the cable's `tuto-wired-<id>`.
#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn tuto_screens() {
    use crate::app::tuto::{screens, steps, texts::Texts};
    use steps::{Link, Mode};
    let values = steps::Values::for_pc(Ipv4Addr::new(192, 168, 1, 27));
    for (link, prefix) in [(Link::Wifi, "tuto-"), (Link::Wired, "tuto-wired-")] {
        for step in &steps::STEPS {
            let Some(mode) = [Mode::Offline, Mode::Auto, Mode::Static]
                .into_iter()
                .find(|&mode| steps::steps_for(mode, link).contains(&step))
            else {
                continue;
            };
            let mut snapper = Snapper::new(ThemeChoice::Dark, 1.0, [1280, 720]);
            snapper.save_with(&format!("{prefix}{}", step.id), |root| {
                screens::show(
                    root,
                    1280.0,
                    &step.screen,
                    Texts::of(Language::Fr),
                    &values,
                    mode,
                    link,
                );
            });
        }
    }
}

/// The setup assistant's pages in a window of 1000 × 650, both themes:
/// the connection with two interfaces and with none, the mode page in
/// the fixed mode, and on the cable without Internet, a console step with
/// a tip, the end; and that step
/// again in narrow windows, where the text goes above the screen: at
/// 720 × 650, and at the minimum window of 720 × 480 scrolled to the
/// end, where the screen's bottom and its caption must show.
#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn tuto_wizard() {
    use crate::app::tuto::{Wizard, steps};
    use steps::Mode;
    let ip = |last| Ipv4Addr::new(192, 168, 1, last);
    let two = || {
        Wizard::new(
            vec![("wlan0".into(), ip(84)), ("eno1".into(), ip(27))],
            Some(ip(27)),
            None,
        )
    };
    let dns_primary = 2 + steps::steps_for(Mode::Auto, steps::Link::Wifi)
        .iter()
        .position(|step| step.id == "dnsPrimary")
        .unwrap();
    let pages: [(&str, Wizard); 6] = [
        ("connection", two()),
        ("no-interface", Wizard::new(vec![], None, None)),
        ("mode", {
            let mut wizard = two();
            wizard.page = 1;
            wizard.set_mode(Mode::Static);
            wizard
        }),
        ("mode-wired", {
            let mut wizard = two();
            wizard.page = 1;
            wizard.set_mode(Mode::Offline);
            wizard.set_link(steps::Link::Wired);
            wizard
        }),
        ("dns-primary", {
            let mut wizard = two();
            wizard.page = dns_primary;
            wizard
        }),
        ("end", {
            let mut wizard = two();
            wizard.page = wizard.pages() - 1;
            wizard
        }),
    ];
    for (name, mut wizard) in pages {
        let narrow = name == "dns-primary";
        for (theme, label) in [(ThemeChoice::Dark, "dark"), (ThemeChoice::Light, "light")] {
            let mut snapper = Snapper::new(theme, 1.0, [1000, 650]);
            snapper.save_with(&format!("tuto-wizard-{name}-{label}"), |root| {
                wizard.ui(root, Language::Fr, None);
            });
        }
        if narrow {
            let mut snapper = Snapper::new(ThemeChoice::Dark, 1.0, [720, 650]);
            snapper.save_with("tuto-wizard-dns-primary-narrow-dark", |root| {
                wizard.ui(root, Language::Fr, None);
            });
            let mut snapper = Snapper::new(ThemeChoice::Dark, 1.0, [720, 480]);
            snapper.frame_with(|root| {
                wizard.ui(root, Language::Fr, None);
            });
            let over_the_page = egui::pos2(360.0, 200.0);
            snapper.events = vec![
                egui::Event::PointerMoved(over_the_page),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -2000.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::default(),
                },
            ];
            snapper.save_with("tuto-wizard-dns-primary-minimum-scrolled-dark", |root| {
                wizard.ui(root, Language::Fr, None);
            });
        }
    }
}

/// The mode page in the app, its header included: in the smallest usual
/// window of 960 × 620 on Wi-Fi with an automatic address, and at its
/// tallest, on the cable with its warning and without Internet, in both
/// themes and in every other language that has its own tutorial file;
/// and in the minimum window of 720 × 480, where it scrolls and must say
/// so.
#[test]
#[ignore = "writes pictures for a visual review; run on demand"]
fn tuto_mode_page() {
    use crate::app::tuto::steps::{Link, Mode};
    let small = [960, 620];
    let cases = [
        (
            "wifi-auto-dark",
            Link::Wifi,
            Mode::Auto,
            Language::Fr,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wifi-auto-light",
            Link::Wifi,
            Mode::Auto,
            Language::Fr,
            ThemeChoice::Light,
            small,
        ),
        (
            "wired-offline-dark",
            Link::Wired,
            Mode::Offline,
            Language::Fr,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-light",
            Link::Wired,
            Mode::Offline,
            Language::Fr,
            ThemeChoice::Light,
            small,
        ),
        (
            "wired-offline-en-dark",
            Link::Wired,
            Mode::Offline,
            Language::En,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-de-dark",
            Link::Wired,
            Mode::Offline,
            Language::De,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-es-dark",
            Link::Wired,
            Mode::Offline,
            Language::Es,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-it-dark",
            Link::Wired,
            Mode::Offline,
            Language::It,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-pt-dark",
            Link::Wired,
            Mode::Offline,
            Language::Pt,
            ThemeChoice::Dark,
            small,
        ),
        (
            "wired-offline-zh-dark",
            Link::Wired,
            Mode::Offline,
            Language::Zh,
            ThemeChoice::Dark,
            small,
        ),
        (
            "narrow-wired-offline-dark",
            Link::Wired,
            Mode::Offline,
            Language::Fr,
            ThemeChoice::Dark,
            [720, 480],
        ),
    ];
    for (name, link, mode, language, theme, size) in cases {
        let mut app = staged(Arc::new(FakeRunner::default()));
        app.language = language;
        app.language_override = Some(language);
        app.theme = theme;
        let mut snapper = Snapper::new(theme, 1.0, size);
        snapper.frame(&mut app);
        app.open_tuto();
        let wizard = app.tuto.as_mut().unwrap();
        wizard.page = 1;
        wizard.set_mode(mode);
        wizard.set_link(link);
        snapper.save(
            &mut app,
            &format!("tuto-wizard-mode-{}x{}-{name}", size[0], size[1]),
        );
    }
}

/// The proof that right-to-left texts display in reading order, read
/// from where egui really puts the glyphs: for every Arabic and Urdu
/// text that starts with a letter of its script, that first letter
/// must be the rightmost glyph of its line.
#[test]
#[ignore = "needs the system's Arabic font; run on demand"]
fn right_to_left_texts_start_on_the_right() {
    let snapper = Snapper::new(ThemeChoice::Dark, 1.0, [400, 100]);
    let mut first = snapper.ctx.run_ui(egui::RawInput::default(), |_| {});
    first.textures_delta.clear();
    let arabic = |c: char| ('\u{0600}'..='\u{06FF}').contains(&c);
    let mut checked = 0;
    for (language, file) in [
        (Language::Ar, include_str!("../../../lang/ar.json")),
        (Language::Ur, include_str!("../../../lang/ur.json")),
    ] {
        let filed: BTreeMap<String, String> = serde_json::from_str(file).unwrap();
        for (key, written) in filed {
            let Some(start) = written.chars().next().filter(|c| arabic(*c)) else {
                continue;
            };
            let shown = language.text(&key).to_owned();
            let line = shown.split('\n').next().unwrap().to_owned();
            let galley = snapper.ctx.fonts_mut(|fonts| {
                fonts.layout_no_wrap(line, egui::FontId::proportional(14.0), egui::Color32::WHITE)
            });
            let glyphs = &galley.rows[0].glyphs;
            let rightmost = glyphs
                .iter()
                .map(|glyph| glyph.pos.x)
                .fold(f32::MIN, f32::max);
            let at = glyphs
                .iter()
                .filter(|glyph| glyph.chr == start)
                .map(|glyph| glyph.pos.x)
                .fold(f32::MIN, f32::max);
            // The first letter may be drawn as part of a ligature a
            // few points in; it still belongs to the last word.
            assert!(
                rightmost - at < 40.0,
                "{}: {key:?} starts {:.0} points from the right edge",
                language.code(),
                rightmost - at
            );
            checked += 1;
        }
    }
    assert!(checked > 300, "only {checked} texts checked");
}

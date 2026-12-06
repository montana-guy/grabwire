//! grabwire Phase 1: tray app, global hotkey, frozen-screenshot overlay,
//! then OCR the selected box and copy the text to the clipboard. All offline.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;

use image::RgbaImage;
use tauri::http::{Request, Response};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, UriSchemeContext,
    WebviewUrl, WebviewWindowBuilder, Wry,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Default hotkey. Ctrl+Shift+X on Windows/Linux, Cmd+Shift+X on Mac.
const SHORTCUT: &str = "CommandOrControl+Shift+X";
const OVERLAY: &str = "overlay";

/// The full-resolution frame grabbed when the hotkey was pressed.
#[derive(Default)]
struct Grab {
    frame: Mutex<Option<RgbaImage>>,
    /// JPEG preview of `frame`, served to the overlay as its background.
    preview: Mutex<Vec<u8>>,
    counter: Mutex<u64>,
    toast_counter: Mutex<u64>,
}

struct Tray(TrayIcon<Wry>);

fn primary_monitor() -> Result<xcap::Monitor, String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("can't list monitors: {e}"))?;
    let mut fallback = None;
    for m in monitors {
        if m.is_primary().unwrap_or(false) {
            return Ok(m);
        }
        fallback.get_or_insert(m);
    }
    fallback.ok_or_else(|| "no monitor found".to_string())
}

/// Hotkey pressed: screenshot first, then show the overlay on top of the frozen frame.
fn start_capture(app: &AppHandle) -> Result<(), String> {
    let overlay = app
        .get_webview_window(OVERLAY)
        .ok_or("overlay window missing")?;
    if overlay.is_visible().unwrap_or(false) {
        return Ok(()); // already selecting
    }

    log("hotkey: capturing");
    let monitor = primary_monitor()?;
    let frame = monitor
        .capture_image()
        .map_err(|e| format!("screen capture failed: {e}"))?;

    let mut jpeg = Vec::new();
    let rgb = image::DynamicImage::ImageRgba8(frame.clone()).to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
        .encode_image(&rgb)
        .map_err(|e| format!("preview encode failed: {e}"))?;

    let grab: State<Grab> = app.state();
    *grab.frame.lock().unwrap() = Some(frame);
    *grab.preview.lock().unwrap() = jpeg;
    let n = {
        let mut c = grab.counter.lock().unwrap();
        *c += 1;
        *c
    };

    // Cover the monitor exactly, in physical pixels.
    let x = monitor.x().unwrap_or(0);
    let y = monitor.y().unwrap_or(0);
    let w = monitor.width().unwrap_or(1920);
    let h = monitor.height().unwrap_or(1080);
    overlay
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    overlay
        .set_size(PhysicalSize::new(w, h))
        .map_err(|e| e.to_string())?;

    log(&format!("captured {w}x{h}, sent show-capture #{n}"));
    // The page loads the new image, then calls `overlay_ready` to be shown.
    overlay
        .emit("show-capture", n)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn overlay_ready(app: AppHandle) -> Result<(), String> {
    log("overlay_ready: showing");
    let overlay = app.get_webview_window(OVERLAY).ok_or("overlay missing")?;
    overlay.show().map_err(|e| e.to_string())?;
    overlay.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn cancel_selection(app: AppHandle) -> Result<(), String> {
    if let Some(o) = app.get_webview_window(OVERLAY) {
        o.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Coordinates arrive already in physical (real screen) pixels:
/// the page scales them by screenshot width / window width.
#[tauri::command]
fn finish_selection(
    app: AppHandle,
    grab: State<Grab>,
    tray: State<Tray>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<String, String> {
    cancel_selection(app.clone())?;

    let guard = grab.frame.lock().unwrap();
    let frame = guard.as_ref().ok_or("nothing captured")?;
    let (fw, fh) = frame.dimensions();
    let x = x.min(fw.saturating_sub(1));
    let y = y.min(fh.saturating_sub(1));
    let w = width.min(fw - x).max(1);
    let h = height.min(fh - y).max(1);

    let crop = image::imageops::crop_imm(frame, x, y, w, h).to_image();
    let path: PathBuf = std::env::temp_dir().join("grabwire-last.png");
    crop.save(&path)
        .map_err(|e| format!("couldn't save crop: {e}"))?;

    log(&format!("Saved {w}x{h} crop to {}", path.display()));
    let _ = tray.0.set_tooltip(Some("grabwire - reading text...".to_string()));
    drop(guard);

    // Read the text off the UI thread so the app never freezes.
    std::thread::spawn(move || {
        let (msg, ok) = match read_text(&app, crop).map(|t| clean_text(&t)) {
            Ok(text) if text.trim().is_empty() => ("No text found in that box".to_string(), false),
            Ok(text) => match arboard::Clipboard::new().and_then(|mut c| c.set_text(text.clone())) {
                Ok(()) => (format!("Copied {} characters", text.chars().count()), true),
                Err(e) => (format!("Read the text but couldn't copy it: {e}"), false),
            },
            Err(e) => (e, false),
        };
        report(&app, &msg);
        toast(&app, &msg, ok);
    });
    Ok(path.display().to_string())
}

/// OCR writes "?" for symbols it can't read, like emoji bullets. Drop a
/// "? " at the start of a line; keep real question marks elsewhere.
fn clean_text(text: &str) -> String {
    text.lines()
        .map(|l| l.strip_prefix("? ").unwrap_or(l).trim_end())
        .filter(|l| *l != "?")
        .collect::<Vec<_>>()
        .join("
")
}

const TOAST: &str = "toast";
const TOAST_W: f64 = 300.0;
const TOAST_H: f64 = 56.0;

/// Show a small popup in the bottom-right corner for about 2 seconds.
fn toast(app: &AppHandle, text: &str, ok: bool) {
    let Some(win) = app.get_webview_window(TOAST) else { return };
    if let Ok(Some(m)) = win.primary_monitor() {
        let scale = m.scale_factor();
        let (mw, mh) = (m.size().width as f64, m.size().height as f64);
        let (mx, my) = (m.position().x as f64, m.position().y as f64);
        let x = mx + mw - (TOAST_W + 24.0) * scale;
        let y = my + mh - (TOAST_H + 72.0) * scale; // clear of the taskbar
        let _ = win.set_position(PhysicalPosition::new(x as i32, y as i32));
    }
    let _ = win.emit("toast", serde_json::json!({ "text": text, "ok": ok }));
    let _ = win.show();

    // Hide it again, unless a newer popup replaced this one meanwhile.
    let grab = app.state::<Grab>();
    let n = {
        let mut c = grab.toast_counter.lock().unwrap();
        *c += 1;
        *c
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(2200));
        let grab = app.state::<Grab>();
        let latest = *grab.toast_counter.lock().unwrap();
        if latest == n {
            if let Some(w) = app.get_webview_window(TOAST) {
                let _ = w.hide();
            }
        }
    });
}

/// The OCR engine, loaded once in the background at startup.
#[derive(Default)]
struct Ocr(OnceLock<Result<OcrEngine, String>>);

fn load_engine(app: &AppHandle) -> Result<OcrEngine, String> {
    let dir = app
        .path()
        .resource_dir()
        .map_err(|e| format!("can't find app folder: {e}"))?
        .join("models");
    let load = |name: &str| {
        Model::load_file(dir.join(name)).map_err(|e| format!("can't load OCR model {name}: {e}"))
    };
    OcrEngine::new(OcrEngineParams {
        detection_model: Some(load("text-detection.onnx")?),
        recognition_model: Some(load("text-recognition.onnx")?),
        ..Default::default()
    })
    .map_err(|e| format!("OCR engine failed to start: {e}"))
}

/// Turn a screen crop into something the OCR reads well.
pub fn prep_image(crop: RgbaImage) -> image::RgbImage {
    prep_image_pad(crop, 3)
}

/// `pad_div`: margin is the box height divided by this (0 = no margin).
pub fn prep_image_pad(crop: RgbaImage, pad_div: u32) -> image::RgbImage {
    let mut rgb = image::DynamicImage::ImageRgba8(crop).to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return rgb;
    }
    let lum = |p: &image::Rgb<u8>| (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3;

    // Dark mode: flip light-on-dark into dark-on-light, which OCR reads far better.
    let mean = rgb.pixels().map(lum).sum::<u32>() as u64 / (w as u64 * h as u64);
    if mean < 110 {
        image::imageops::invert(&mut rgb);
    }

    // Background = the most common brightness along the border.
    let mut hist = [0u32; 256];
    for x in 0..w {
        hist[lum(rgb.get_pixel(x, 0)) as usize] += 1;
        hist[lum(rgb.get_pixel(x, h - 1)) as usize] += 1;
    }
    for y in 0..h {
        hist[lum(rgb.get_pixel(0, y)) as usize] += 1;
        hist[lum(rgb.get_pixel(w - 1, y)) as usize] += 1;
    }
    let bg_l = (0..256).max_by_key(|&i| hist[i]).unwrap() as i32;
    let bg = *rgb
        .pixels()
        .find(|p| (lum(p) as i32 - bg_l).abs() <= 2)
        .unwrap_or(&image::Rgb([255, 255, 255]));
    let ink = |p: &image::Rgb<u8>| (lum(p) as i32 - bg_l).abs() > 60;

    // Erase a text cursor: the first or last 1-2 ink columns, if they are one
    // straight vertical line as tall as the whole line of text (top of the
    // capitals to the bottom of the tails). Letters like "l" stop at the baseline.
    let span = |img: &image::RgbImage, x: u32| {
        let ys: Vec<u32> = (0..h).filter(|&y| ink(img.get_pixel(x, y))).collect();
        ys.first().map(|&a| (a, *ys.last().unwrap(), ys.len() as u32))
    };
    for from_left in [true, false] {
        let cols: Vec<u32> = (0..w).filter(|&x| span(&rgb, x).is_some()).collect();
        if cols.len() > 6 {
            let pick: Vec<u32> = if from_left { cols.iter().take(2).copied().collect() } else { cols.iter().rev().take(2).copied().collect() };
            // Is the caret one column or two adjacent ones?
            let caret: Vec<u32> = if pick[0].abs_diff(pick[1]) == 1
                && span(&rgb, pick[1]).map_or(false, |(_, _, n)| n * 2 > span(&rgb, pick[0]).unwrap().2)
            { pick.clone() } else { vec![pick[0]] };
            let (ct, cb, cn) = caret.iter().filter_map(|&x| span(&rgb, x))
                .fold((h, 0, 0), |(t, b, n), (a, z, k)| (t.min(a), b.max(z), n.max(k)));
            // Text extent from everything else.
            let (mut tt, mut tb) = (h, 0);
            for &x in &cols {
                if caret.contains(&x) { continue; }
                let Some((a, z, _)) = span(&rgb, x) else { continue };
                tt = tt.min(a);
                tb = tb.max(z);
            }
            let solid = cn + 1 >= cb - ct + 1; // no gaps: a straight line
            if solid && tb > tt && ct <= tt + 1 && cb + 1 >= tb {
                for &cx in &caret {
                    for y in ct..=cb {
                        // Only wipe the line itself, not letter parts touching it.
                        if ink(rgb.get_pixel(cx, y)) {
                            rgb.put_pixel(cx, y, bg);
                        }
                    }
                }
            }
        }
    }

    // Give letters breathing room so tails like "j" and "g" aren't clipped.
    let pad = if pad_div == 0 { 0 } else { (h / pad_div).max(4) };
    let mut padded = image::RgbImage::from_pixel(w + pad * 2, h + pad * 2, bg);
    image::imageops::replace(&mut padded, &rgb, pad as i64, pad as i64);

    // Screen text is tiny compared to the scanned pages OCR is trained on:
    // enlarge it (3x for short boxes, 2x otherwise, capped for speed).
    let (pw, ph) = padded.dimensions();
    let scale = if h < 60 { 3 } else { 2 };
    if pw * scale <= 4000 {
        padded = image::imageops::resize(&padded, pw * scale, ph * scale, image::imageops::FilterType::CatmullRom);
    }
    padded
}

fn read_text(app: &AppHandle, crop: RgbaImage) -> Result<String, String> {
    let started = std::time::Instant::now();
    let engine = app
        .state::<Ocr>()
        .inner()
        .0
        .get_or_init(|| load_engine(app))
        .as_ref()
        .map_err(|e| e.clone())?;

    let rgb = prep_image(crop);
    let source = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions())
        .map_err(|e| format!("bad image: {e}"))?;
    let input = engine
        .prepare_input(source)
        .map_err(|e| format!("OCR prep failed: {e}"))?;
    let text = engine
        .get_text(&input)
        .map_err(|e| format!("OCR failed: {e}"))?;
    log(&format!("OCR took {} ms", started.elapsed().as_millis()));
    Ok(text)
}

/// Serves the frozen screenshot to the overlay page at grab://localhost/shot
/// (http://grab.localhost/shot on Windows).
fn serve_preview(ctx: UriSchemeContext<'_, Wry>, _req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let bytes = ctx
        .app_handle()
        .state::<Grab>()
        .preview
        .lock()
        .unwrap()
        .clone();
    Response::builder()
        .header("Content-Type", "image/jpeg")
        .header("Cache-Control", "no-store")
        .header("Access-Control-Allow-Origin", "*")
        .body(Cow::Owned(bytes))
        .unwrap()
}

/// Append a line to %TEMP%\grabwire.log so problems are visible without a console.
fn log(msg: &str) {
    use std::io::Write;
    eprintln!("grabwire: {msg}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("grabwire.log"))
    {
        let _ = writeln!(f, "{msg}");
    }
}

#[tauri::command]
fn log_from_page(msg: String) {
    log(&format!("page: {msg}"));
}

fn report(app: &AppHandle, msg: &str) {
    log(msg);
    if let Some(t) = app.try_state::<Tray>() {
        let _ = t.0.set_tooltip(Some(format!("grabwire - {msg}")));
    }
}

pub fn run() {
    // Any crash in a background thread gets written to the log file.
    std::panic::set_hook(Box::new(|info| log(&format!("CRASH: {info}"))));
    tauri::Builder::default()
        .manage(Grab::default())
        .manage(Ocr::default())
        .register_uri_scheme_protocol("grab", serve_preview)
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if let Err(e) = start_capture(app) {
                            report(app, &e);
                            toast(app, &e, false);
                        }
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            overlay_ready,
            cancel_selection,
            finish_selection,
            log_from_page
        ])
        .setup(|app| {
            // One overlay, created once and kept hidden, so the hotkey feels instant.
            WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("index.html".into()))
                .title("grabwire")
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .shadow(false)
                .visible(false)
                .build()?;

            // Small "Copied!" popup, also created once and kept hidden.
            WebviewWindowBuilder::new(app, TOAST, WebviewUrl::App("toast.html".into()))
                .title("grabwire")
                .inner_size(TOAST_W, TOAST_H)
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .shadow(false)
                .visible(false)
                .build()?;

            // Tray icon with Capture / Quit.
            let capture = MenuItem::with_id(app, "capture", "Capture (Ctrl+Shift+X)", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit grabwire", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&capture, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("grabwire - Ctrl+Shift+X to grab")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "capture" => {
                        if let Err(e) = start_capture(app) {
                            report(app, &e);
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let tray = tray.build(app)?;
            app.manage(Tray(tray));

            // Hotkey. If another app already owns it, keep running and say so in the tray.
            log("started");
            // Warm up the OCR engine now so the first grab is fast.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let ok = handle.state::<Ocr>().inner().0.get_or_init(|| load_engine(&handle)).is_ok();
                log(if ok { "OCR engine ready" } else { "OCR engine failed to load" });
            });
            if let Err(e) = app.global_shortcut().register(SHORTCUT) {
                report(
                    app.handle(),
                    &format!("hotkey {SHORTCUT} is taken ({e}); use the tray menu"),
                );
            } else {
                log(&format!("hotkey {SHORTCUT} registered"));
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start grabwire")
        // Stay alive in the tray even when no window is open.
        .run(|_app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}

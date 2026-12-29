//! The picture under the frame (ui.json `wallpaper`). A picture the person brings is never changed: `import` makes a
//! copy in the library (the data dir's `wallpapers`, named by a hash of the original's bytes), turned upright, at most
//! `most` px on its longest side and saved as JPEG (PNG where it is see-through), with a thumbnail in `thumbs`. A
//! moving picture (GIF, animated WebP or PNG) is kept as it came, beside a still of its first frame for when motion is
//! off. GPUI's `img` draws it under the frame; the frame's shader reads it through `backdrop`, blurs, greys and dims
//! it there, and draws the field's dots and the traced shadows over it (`Look::frame_shader`).

use crate::live;
use crate::look::{Look, hsla};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, Bounds, CornerShape, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, PathFilter, Pixels, RenderImage, Size, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, point, px, size,
};
use parallax_system::{FilePick, FileSource, pick_files};
use scute_config::store::data_dir;
use scute_config::{Fit, Source, Wallpaper};
use std::hash::Hasher;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the frame shows now.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// The field alone, as the window always was.
    Field,
    /// A picture: its file and its size in device px.
    Picture(PathBuf, Size<f32>),
    /// A film or moving picture, played by ffmpeg (`Player`): its file, and its still with the still's size.
    Film(PathBuf, PathBuf, Size<f32>),
    /// A picture was asked for and can't be shown: the field shows, and this is why.
    Broken(String),
}

impl Shown {
    /// Whether a picture lies under the frame.
    pub fn is_picture(&self) -> bool {
        match self {
            Shown::Picture(..) | Shown::Film(..) => true,
            Shown::Field | Shown::Broken(_) => false,
        }
    }
}

/// The newest choice of picture: every `show` is one, so an import finishing late cannot
/// overwrite a click that came after it started (last choice wins, not last finisher).
static CHOICE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Shows a picture (`None`: the field again). The file stays in the settings for when the picture comes back.
pub fn show(file: Option<&Path>, cx: &mut App) {
    CHOICE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let file = file.map(|f| ("ui/wallpaper/file", f.to_string_lossy().into_owned().into()));
    let source = if file.is_some() { "picture" } else { "field" };
    for (path, value) in [("ui/wallpaper/source", source.into())]
        .into_iter()
        .chain(file)
    {
        if let Err(e) = live::set(cx, path, value) {
            log::warn!("wallpaper: {e}");
        }
    }
}

/// Imports pictures off the main thread, then shows the last one that came in.
pub fn take(files: Vec<PathBuf>, cx: &mut App) {
    let w = live::design(cx).ui.wallpaper.clone();
    let (kinds, films) = (w.kinds.clone(), w.films.clone());
    let ours = |f: &PathBuf| {
        let ext = f
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        kinds.contains(&ext) || films.contains(&ext)
    };
    let files: Vec<PathBuf> = files.into_iter().filter(ours).collect();
    if files.is_empty() {
        return;
    }
    let choice = CHOICE.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let work = cx.background_executor().spawn(async move {
        let done = files.iter().map(|f| import(f, &w));
        done.inspect(|r| {
            if let Err(e) = r {
                log::warn!("wallpaper not imported: {e}")
            }
        })
        .flatten()
        .last()
    });
    cx.spawn(async move |cx| {
        if let Some(file) = work.await
            && CHOICE.load(std::sync::atomic::Ordering::SeqCst) == choice
        {
            cx.update(|cx| show(Some(&file), cx));
        }
    })
    .detach();
}

/// Asks for pictures with the system's file picker and takes them.
pub fn choose(window: &mut Window, cx: &mut App) {
    let w = &live::design(cx).ui.wallpaper;
    let (kinds, films) = (w.kinds.clone(), w.films.clone());
    let pick = FilePick::new()
        .filter(PathFilter::new("Pictures").extensions(kinds))
        .filter(PathFilter::new("Films").extensions(films))
        .multiple(true);
    let picked = pick_files(window, cx, pick);
    cx.spawn(async move |cx| {
        let files: Vec<PathBuf> = match picked.await {
            Ok(files) => files
                .into_iter()
                .filter_map(|f| match f.source {
                    FileSource::Path(p) => Some(p),
                    _ => None,
                })
                .collect(),
            Err(e) => {
                log::warn!("wallpaper picker: {e:?}");
                return;
            }
        };
        cx.update(|cx| take(files, cx));
    })
    .detach();
}

/// Shows the library's next picture after the one showing (the first when none is).
pub fn next(cx: &mut App) {
    let all = pictures();
    let w = &live::design(cx).ui.wallpaper;
    let at = all
        .iter()
        .position(|p| w.source == Source::Picture && *p == Path::new(&w.file));
    let next = at.map_or(0, |i| i + 1) % all.len().max(1);
    if let Some(p) = all.get(next) {
        show(Some(p), cx)
    }
}

/// The library as a row of thumbnails under the settings' file row: a press shows one, the secondary button takes
/// it out of the library. A picture that can't be shown says why beside them.
pub fn shelf(look: &Look) -> AnyElement {
    let (w, r) = (&look.ui.wallpaper, &look.roles);
    let side = look.g(w.shelf);
    let why = match shown(w) {
        Shown::Broken(why) => Some(why),
        Shown::Field | Shown::Picture(..) | Shown::Film(..)
            if w.source == Source::Picture && needs_player(Path::new(&w.file)) && !player() =>
        {
            Some(w.no_player.clone())
        }
        Shown::Field | Shown::Picture(..) | Shown::Film(..) => None,
    };
    let chosen = (w.source == Source::Picture).then(|| PathBuf::from(&w.file));
    let thumbs = pictures().into_iter().filter_map(|p| Some((thumb(&p)?, p)));
    div()
        .flex()
        .flex_wrap()
        .gap(look.g(2.))
        .pb(look.g(2.))
        .pr(look.g(4.))
        .justify_end()
        .children(thumbs.enumerate().map(|(i, (small, p))| {
            let on = chosen.as_ref() == Some(&p);
            let (shows, goes) = (p.clone(), p);
            div()
                .id(("wallpaper", i))
                .size(side)
                .rounded(look.g(2.))
                .corner_shape(CornerShape::Continuous)
                .overflow_hidden()
                .when(on, |d| d.border(look.px(1.)).border_color(hsla(r.accent)))
                .child(img(small).size_full().object_fit(ObjectFit::Cover))
                .on_click(move |_, _, cx| show(Some(&shows), cx))
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    if on {
                        show(None, cx)
                    }
                    delete(&goes)
                })
        }))
        .children(why.map(|why| div().text_color(hsla(r.ink3)).child(why)))
        .into_any_element()
}

/// How long ffmpeg has to say its version before it counts as not there.
const PROBE: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether ffmpeg is there to play films and moving pictures (asked once, and never for longer than `PROBE`).
pub fn player() -> bool {
    static THERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *THERE.get_or_init(|| {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.arg("-version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        run_bounded(&mut cmd, PROBE).is_ok_and(|s| s.success())
    })
}

/// A film or moving picture playing: ffmpeg decodes it in a loop at `fps` (with `decode`'s arguments), a thread
/// reads its frames, and a channel of one holds the newest. Nobody taking frames (the window behind others) blocks
/// ffmpeg, so memory stays flat. Dropping it ends ffmpeg and waits for it: no process is left behind.
pub struct Player {
    pub file: PathBuf,
    child: std::process::Child,
    frames: std::sync::mpsc::Receiver<Arc<RenderImage>>,
}

impl Player {
    /// Plays `file`, whose still is `still` px, at most `film_most` on its longest side.
    pub fn start(file: &Path, still: Size<f32>, w: &Wallpaper) -> Result<Self, String> {
        let k = (w.film_most as f32 / still.width.max(still.height).max(1.)).min(1.);
        let even = |v: f32| ((v * k / 2.).round() as u32).max(1) * 2;
        // Bounded before any multiplication: a huge `filmMost` setting must not overflow the frame size.
        let (fw, fh) = (
            even(still.width).min(16_384),
            even(still.height).min(16_384),
        );
        let frame_bytes = (fw as usize)
            .checked_mul(fh as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|n| *n <= (1 << 28))
            .ok_or("wallpaper film is too large to play")?;
        let mut child = std::process::Command::new("ffmpeg")
            .args(["-v", "error"])
            .args(&w.decode)
            .args(["-re", "-stream_loop", "-1", "-i"])
            .arg(file)
            .args(["-an", "-vf"])
            .arg(format!("scale={fw}:{fh},fps={}", w.fps.max(1.)))
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "-"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let mut out = match child.stdout.take() {
            Some(out) => out,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ffmpeg: no output".into());
            }
        };
        let (send, frames) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            // GPUI keeps images as BGRA, as ffmpeg writes them here.
            let mut buf = vec![0; frame_bytes];
            while std::io::Read::read_exact(&mut out, &mut buf).is_ok() {
                let Some(frame) = image::RgbaImage::from_raw(fw, fh, buf.clone()) else {
                    break;
                };
                let image = Arc::new(RenderImage::new([image::Frame::new(frame)]));
                if send.send(image).is_err() {
                    break;
                }
            }
        });
        Ok(Player {
            file: file.to_owned(),
            child,
            frames,
        })
    }

    /// The newest frame, if one came since the last.
    pub fn next(&self) -> Option<Arc<RenderImage>> {
        self.frames.try_recv().ok()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The library: `wallpapers` in our data folder (`~/.local/share/scute`), or `%APPDATA%\scute\wallpapers`.
pub fn library() -> Option<PathBuf> {
    // Windows keeps it in the roaming folder, whatever HOME a launcher sets; elsewhere it is with our data.
    let own = if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("scute"))
    } else {
        data_dir()
    };
    own.map(|d| d.join("wallpapers"))
}

/// The pictures in the library, oldest first: each one's shown file (the moving one where there is one).
pub fn pictures() -> Vec<PathBuf> {
    let Some(Ok(dir)) = library().map(std::fs::read_dir) else {
        return Vec::new();
    };
    let files: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    // A still that stands for a moving picture beside it isn't listed on its own.
    let stands_for: Vec<PathBuf> = files
        .iter()
        .filter(|p| moving(p))
        .filter_map(|p| still(p))
        .collect();
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = files
        .into_iter()
        .filter(|p| !stands_for.contains(p))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).ok(), p))
        .map(|(t, p)| (t.unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// A picture's thumbnail in the library.
pub fn thumb(picture: &Path) -> Option<PathBuf> {
    let stem = picture.file_stem()?;
    Some(library()?.join("thumbs").join(stem).with_extension("jpg"))
}

/// Takes a picture out of the library, with its still and its thumbnail.
pub fn delete(picture: &Path) {
    let files = [Some(picture.to_owned()), still(picture), thumb(picture)];
    for f in files.into_iter().flatten() {
        if let Err(e) = std::fs::remove_file(&f)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("cannot delete {}: {e}", f.display());
        }
    }
}

/// A moving picture in the library is `<hash>.moving.<ext>`; its still is `<hash>.jpg` or `<hash>.png`.
fn moving(p: &Path) -> bool {
    p.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".moving"))
}

/// Whether a moving picture plays through ffmpeg (`Player`). An animated WebP is drawn by GPUI itself (ffmpeg has
/// no decoder for it), so it needs none. The one answer both the frame and the shelf's words use.
fn needs_player(p: &Path) -> bool {
    moving(p)
        && !p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
}

/// The still of a moving picture.
fn still(p: &Path) -> Option<PathBuf> {
    let stem = p.file_stem()?.to_str()?.trim_end_matches(".moving");
    ["jpg", "png"]
        .iter()
        .map(|ext| p.with_file_name(format!("{stem}.{ext}")))
        .find(|s| s != p && s.exists())
}

/// What the frame shows for these settings: checks the file is there and reads its size (its header only).
pub fn shown(w: &Wallpaper) -> Shown {
    if w.source == Source::Field {
        return Shown::Field;
    }
    let file = PathBuf::from(&w.file);
    let film = (w.motion && needs_player(&file) && player()).then(|| file.clone());
    // Only an animated WebP moves without the player: any other moving picture shows its still.
    let file = match moving(&file) && (!w.motion || needs_player(&file)) {
        true => still(&file).unwrap_or(file),
        false => file,
    };
    match image::image_dimensions(&file) {
        Ok((x, y)) => match film {
            Some(f) => Shown::Film(f, file, size(x as f32, y as f32)),
            None => Shown::Picture(file, size(x as f32, y as f32)),
        },
        Err(e) => {
            let why = format!("{}: {e}", file.display());
            log::warn!("wallpaper: {why}");
            Shown::Broken(why)
        }
    }
}

/// Runs a command to completion, killing it past `wait`: a stuck ffmpeg must not hang an import for ever.
fn run_bounded(
    cmd: &mut std::process::Command,
    wait: std::time::Duration,
) -> std::io::Result<std::process::ExitStatus> {
    let mut child = cmd.spawn()?;
    let end = std::time::Instant::now() + wait;
    loop {
        match child.try_wait()? {
            Some(s) => return Ok(s),
            None if std::time::Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "gave up waiting",
                ));
            }
        }
    }
}

/// Copies a picture into the library (see the top of this file) and answers the file to show. Slow: run it off the
/// main thread.
pub fn import(from: &Path, w: &Wallpaper) -> Result<PathBuf, String> {
    let dir = library().ok_or("no data folder")?;
    std::fs::create_dir_all(dir.join("thumbs")).map_err(|e| e.to_string())?;
    let failed = |e: std::io::Error| format!("{}: {e}", from.display());
    let mut hash = std::hash::DefaultHasher::new();
    let mut file = std::io::BufReader::new(std::fs::File::open(from).map_err(failed)?);
    loop {
        let chunk = std::io::BufRead::fill_buf(&mut file).map_err(failed)?;
        if chunk.is_empty() {
            break;
        }
        hash.write(chunk);
        let n = chunk.len();
        std::io::BufRead::consume(&mut file, n);
    }
    let stem = format!("{:016x}", hash.finish());
    let ext = from
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    // Everything this import writes is named by `stem`. When a step fails, what it wrote goes again, and what was
    // there before (the same picture, imported earlier) stays.
    let mine = || -> Vec<PathBuf> {
        let named = format!("{stem}.");
        [dir.clone(), dir.join("thumbs")]
            .iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&named))
            })
            .collect()
    };
    let before = mine();
    let made = (|| -> Result<PathBuf, String> {
        // A film: converted once to H.264 without sound, at most `film_most`; the original where that fails.
        let film = w.films.contains(&ext).then(|| {
            let most = w.film_most;
            let scale = format!(
                "scale='min({most},iw)':'min({most},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2"
            );
            let converted = w.encoders.iter().find_map(|(kind, args)| {
                let to = dir.join(format!("{stem}.moving.{kind}"));
                let mut cmd = std::process::Command::new("ffmpeg");
                cmd.args(["-v", "error", "-y", "-i"])
                    .arg(from)
                    .args(["-an", "-vf", &scale])
                    .args(args)
                    .arg(&to)
                    .stdin(std::process::Stdio::null());
                let done = run_bounded(&mut cmd, std::time::Duration::from_secs(1800))
                    .is_ok_and(|s| s.success());
                if !done {
                    let _ = std::fs::remove_file(&to);
                }
                done.then_some(to)
            });
            match converted {
                Some(to) => Ok(to),
                None => {
                    let to = dir.join(format!("{stem}.moving.{ext}"));
                    std::fs::copy(from, &to).map(|_| to).map_err(failed)
                }
            }
        });
        let film = film.transpose()?;
        let bytes = match film {
            Some(_) => Vec::new(),
            None => {
                // Whole into memory, so only up to a sane size: a multi-GB TIFF must not abort the app.
                let size = std::fs::metadata(from).map(|m| m.len()).unwrap_or(0);
                if size > (512 << 20) {
                    return Err(format!(
                        "{}: too big to import as a picture",
                        from.display()
                    ));
                }
                std::fs::read(from).map_err(failed)?
            }
        };
        // What `image` can't read (AVIF, HEIC, a film's first frame) goes through ffmpeg when there is one.
        let (mut picture, format) = upright(&bytes).or_else(|why| {
            // Scaled to `most` and written to a file: the grab is bounded in time, size and memory.
            let frame_path = dir.join(format!("{stem}.frame.png"));
            let grabbed = (|| -> Option<Vec<u8>> {
                let scale = format!(
                    "scale='min({},iw)':'min({},ih)':force_original_aspect_ratio=decrease",
                    w.most, w.most
                );
                let mut cmd = std::process::Command::new("ffmpeg");
                cmd.args(["-v", "error", "-i"])
                    .arg(from)
                    .args([
                        "-frames:v",
                        "1",
                        "-vf",
                        &scale,
                        "-f",
                        "image2pipe",
                        "-c:v",
                        "png",
                    ])
                    .arg(&frame_path)
                    .stdin(std::process::Stdio::null());
                if !run_bounded(&mut cmd, std::time::Duration::from_secs(120))
                    .map(|s| s.success())
                    .unwrap_or(false)
                {
                    return None;
                }
                let bytes = std::fs::read(&frame_path).ok()?;
                (bytes.len() <= (128 << 20)).then_some(bytes)
            })();
            let _ = std::fs::remove_file(&frame_path);
            match grabbed {
                Some(bytes) => upright(&bytes).map(|(p, _)| (p, None)).map_err(|_| why),
                None => Err(why),
            }
        })?;
        let shown = match format.filter(|f| film.is_none() && animated(*f, &bytes)) {
            Some(f) => {
                let ext = f.extensions_str().first().copied().unwrap_or("gif");
                let path = dir.join(format!("{stem}.moving.{ext}"));
                std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
                Some(path)
            }
            None => None,
        };
        if picture.width().max(picture.height()) > w.most {
            picture = picture.resize(w.most, w.most, image::imageops::FilterType::Lanczos3);
        }
        let see_through = picture.color().has_alpha();
        let still = dir.join(format!(
            "{stem}.{}",
            if see_through { "png" } else { "jpg" }
        ));
        save(&picture, &still, see_through, w.quality)?;
        let small = picture.thumbnail(w.thumb, w.thumb);
        let thumbs = dir.join("thumbs").join(format!("{stem}.jpg"));
        save(
            &DynamicImage::ImageRgb8(small.to_rgb8()),
            &thumbs,
            false,
            w.quality,
        )?;
        Ok(film.or(shown).unwrap_or(still))
    })();
    if made.is_err() {
        for f in mine().into_iter().filter(|f| !before.contains(f)) {
            if let Err(e) = std::fs::remove_file(&f) {
                log::warn!("wallpaper: cannot clear {}: {e}", f.display());
            }
        }
    }
    made
}

/// A picture's first frame turned as its EXIF says, and the format it came in.
fn upright(bytes: &[u8]) -> Result<(DynamicImage, Option<ImageFormat>), String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    picture.apply_orientation(orientation);
    Ok((picture, format))
}

/// Whether a picture's file holds more than one frame.
fn animated(format: ImageFormat, bytes: &[u8]) -> bool {
    let cursor = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(cursor)
            .map(|d| d.into_frames().take(2).count() > 1)
            .unwrap_or(false),
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(cursor)
            .map(|d| d.has_animation())
            .unwrap_or(false),
        ImageFormat::Png => image::codecs::png::PngDecoder::new(cursor)
            .and_then(|d| d.is_apng())
            .unwrap_or(false),
        _ => false,
    }
}

fn save(picture: &DynamicImage, to: &Path, see_through: bool, quality: u8) -> Result<(), String> {
    let file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut out = std::io::BufWriter::new(file);
    let done = if see_through {
        picture.write_to(&mut out, ImageFormat::Png)
    } else {
        let encoder =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
        picture.to_rgb8().write_with_encoder(encoder)
    };
    done.map_err(|e| format!("{}: {e}", to.display()))
}

/// The least a tile is drawn at, on its shorter side, in device px: a tinier picture is scaled up to it, so a 1x1
/// picture can't fill the window with millions of tiles. Pictures this size and up tile pixel for pixel, as ever. (A constant
/// until `ui.json` `wallpaper` gains a field for it: that file and its serde struct are edited elsewhere.)
const LEAST_TILE: f32 = 64.;

/// Where the picture lies in a window of `area` (logical px) at `scale` device px per logical px: one place, or the
/// tiles of `Fit::Tile`.
pub fn place(
    w: &Wallpaper,
    picture: Size<f32>,
    area: Size<Pixels>,
    scale: f32,
) -> Vec<Bounds<Pixels>> {
    let (aw, ah) = (f32::from(area.width), f32::from(area.height));
    let (pw, ph) = (picture.width.max(1.), picture.height.max(1.));
    let k = match w.fit {
        Fit::Cover => (aw / pw).max(ah / ph),
        Fit::Contain => (aw / pw).min(ah / ph),
        Fit::Tile => (LEAST_TILE / pw.min(ph)).max(1.) / scale.max(1.),
        Fit::Centre => 1. / scale.max(1.),
    };
    let (sw, sh) = (pw * k, ph * k);
    let one = |x: f32, y: f32| Bounds::new(point(px(x), px(y)), size(px(sw), px(sh)));
    if w.fit == Fit::Tile {
        // Tiles are at least `LEAST_TILE` on a side, so their count is bounded by the window's size.
        let (across, down) = ((aw / sw).ceil() as usize, (ah / sh).ceil() as usize);
        return (0..down)
            .flat_map(|j| (0..across).map(move |i| (i, j)))
            .map(|(i, j)| one(i as f32 * sw, j as f32 * sh))
            .collect();
    }
    let [fx, fy] = w.position.map(|v| v.clamp(0., 1.));
    vec![one((aw - sw) * fx, (ah - sh) * fy)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_player_plays_and_leaves_no_ffmpeg_behind() {
        if !player() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("scute-player-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let film = dir.join("film.gif");
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=64x36:rate=10",
                "-t",
                "1",
            ])
            .arg(&film)
            .status()
            .expect("ffmpeg runs");
        assert!(made.success());
        let w = scute_config::Design::defaults()
            .expect("the bundled design")
            .ui
            .wallpaper;
        let playing = Player::start(&film, size(64., 36.), &w).expect("ffmpeg starts");
        let pid = playing.child.id();
        let first = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            playing.next()
        });
        let first = first.expect("a frame within five seconds");
        assert_eq!(first.size(0), size(64.into(), 36.into()));
        drop(playing);
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "ffmpeg is gone"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_picture_lies_by_its_fit() {
        let design = scute_config::Design::defaults().expect("the bundled design");
        let rows: &[(Fit, [f32; 2], [f32; 2], f32, &[[f32; 4]])] = &[
            // fit, position, picture px, scale, places (x, y, w, h)
            (
                Fit::Cover,
                [0.5, 0.5],
                [400., 100.],
                1.,
                &[[-100., 0., 400., 100.]],
            ),
            (
                Fit::Cover,
                [0., 0.5],
                [400., 100.],
                1.,
                &[[0., 0., 400., 100.]],
            ),
            (
                Fit::Contain,
                [0.5, 0.5],
                [400., 100.],
                1.,
                &[[0., 25., 200., 50.]],
            ),
            (
                Fit::Centre,
                [0.5, 0.5],
                [100., 50.],
                2.,
                &[[75., 37.5, 50., 25.]],
            ),
            (
                Fit::Tile,
                [0.5, 0.5],
                [200., 100.],
                1.,
                &[[0., 0., 200., 100.]],
            ),
            (
                Fit::Tile,
                [0.5, 0.5],
                [150., 100.],
                1.,
                &[[0., 0., 150., 100.], [150., 0., 150., 100.]],
            ),
            // A 1x1 picture tiles at the least tile size, not 20 000 times.
            (
                Fit::Tile,
                [0.5, 0.5],
                [1., 1.],
                1.,
                &[
                    [0., 0., 64., 64.],
                    [64., 0., 64., 64.],
                    [128., 0., 64., 64.],
                    [192., 0., 64., 64.],
                    [0., 64., 64., 64.],
                    [64., 64., 64., 64.],
                    [128., 64., 64., 64.],
                    [192., 64., 64., 64.],
                ],
            ),
            // A thin strip keeps its shape: its short side reaches the least.
            (
                Fit::Tile,
                [0.5, 0.5],
                [400., 2.],
                1.,
                &[[0., 0., 12800., 64.], [0., 64., 12800., 64.]],
            ),
        ];
        for (fit, position, [pw, ph], scale, want) in rows {
            let w = Wallpaper {
                fit: *fit,
                position: *position,
                ..design.ui.wallpaper.clone()
            };
            let got: Vec<[f32; 4]> = place(&w, size(*pw, *ph), size(px(200.), px(100.)), *scale)
                .iter()
                .map(|b| [b.origin.x, b.origin.y, b.size.width, b.size.height].map(f32::from))
                .collect();
            assert_eq!(&got, want, "{fit:?} at {position:?}");
        }
    }
}

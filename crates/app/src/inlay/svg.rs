//! A picture file, read off the window's thread. One that is no raster picture is a drawing (SVG): a program's file,
//! so untrusted. It is checked before anything draws it, and it is read from its bytes alone, so nothing it points at
//! outside itself is loaded (GPUI's own reading of a path would read the files it names). No SVG script ever runs.
//! GPUI draws a drawing sharp at any size; one with CSS animations that Parallax's engine draws whole also plays.

use data_url::DataUrl;
use image::ImageReader;
use parallax::gpui::{App, Asset, ImageDecodeLimits, RenderImage};
use parallax_animated_svg::{Drawing, Playback, Stylesheet, Surroundings};
use roxmltree::{Document, Node, NodeId, ParsingOptions};
use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::path::PathBuf;
use std::sync::Arc;

/// Why a picture isn't shown, in the words its place says.
const BIG: &str = "This drawing is too big to show";
const UNSAFE: &str = "This drawing can't be shown safely";
const UNREAD: &str = "Can't read this picture";

/// The most a picture file is read, as GPUI's own limit.
pub(super) const MOST_BYTES: u64 = 128 * 1024 * 1024;
/// The most a drawing may be: bytes, elements inside one another, and elements drawn with every `<use>` followed.
const MOST_SVG_BYTES: usize = 4_000_000;
const MOST_DEEP: usize = 128;
const MOST_DRAWN: u64 = 50_000;
/// A larger drawing stays still: playing it rebuilds every shape at each frame, on the window's thread.
const MOST_MOVING: u64 = 2_000;
/// The longest side a drawing is first drawn at, in its own units; GPUI draws it again at the size it is shown.
const FIRST_SIDE: f32 = 2048.;
/// What a drawing may embed. A drawing inside a drawing would escape the checks here.
const EMBEDS: &[(&str, &str)] = &[
    ("image", "png"),
    ("image", "jpeg"),
    ("image", "gif"),
    ("image", "webp"),
];
/// Filter settings whose cost grows with their value: (element, attribute, the most).
const COSTS: &[(&str, &str, f32)] = &[
    ("feTurbulence", "numOctaves", 8.),
    ("feMorphology", "radius", 64.),
    ("feConvolveMatrix", "order", 9.),
];

/// A picture as read: what shows still, and the same drawing playing, if it moves.
#[derive(Clone)]
pub struct Drawn {
    pub still: Arc<RenderImage>,
    pub moving: Option<Arc<Drawing>>,
}

/// The loader of a picture file, by its path and whether motion is reduced.
pub struct PictureFile;

impl Asset for PictureFile {
    type Source = (PathBuf, bool);
    type Output = Result<Drawn, &'static str>;

    fn load(
        (path, _): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let decoder = cx.image_decoder().clone();
        let renderer = cx.svg_renderer();
        let around = Surroundings::new(cx);
        cx.background_executor().spawn(async move {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| f.take(MOST_BYTES).read_to_end(&mut bytes))
                .map_err(|_| UNREAD)?;
            let raster = decoder.decode(&bytes, None, ImageDecodeLimits::default());
            if let Some(still) = raster.map_err(|_| UNREAD)? {
                return Ok(Drawn {
                    still: Arc::new(still),
                    moving: None,
                });
            }
            let (text, drawn) = checked(&bytes)?;
            let size = renderer
                .parse_svg(&bytes)
                .map_err(|_| UNREAD)?
                .intrinsic_size();
            let scale = (FIRST_SIDE / size.width.max(size.height)).min(1.);
            let still = renderer
                .render_single_frame(&bytes, scale)
                .map_err(|_| UNREAD)?;
            // The engine only where it draws all the file asks for, and there is something to play.
            let moving = (drawn <= MOST_MOVING)
                .then(|| Drawing::parse(text, &Stylesheet::parse(""), &around).ok())
                .flatten()
                .filter(|d| d.playback() != Playback::Still && d.skipped().next().is_none())
                .map(Arc::new);
            Ok(Drawn { still, moving })
        })
    }
}

/// A drawing's text and how many elements it draws, if it is within every limit.
fn checked(bytes: &[u8]) -> Result<(&str, u64), &'static str> {
    if bytes.len() > MOST_SVG_BYTES {
        return Err(BIG);
    }
    // A packed drawing (svgz) isn't text: it would unpack to any size.
    let text = std::str::from_utf8(bytes).map_err(|_| UNREAD)?;
    let options = ParsingOptions {
        allow_dtd: true,
        nodes_limit: 4 * MOST_DRAWN as u32,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options).map_err(|_| UNREAD)?;
    let mut ids = HashMap::new();
    // What the embedded pictures take once unpacked, together.
    let mut unpacked = 0u64;
    for node in document.descendants().filter(Node::is_element) {
        if node.ancestors().nth(MOST_DEEP).is_some() {
            return Err(BIG);
        }
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
        let tag = node.tag_name().name();
        let embeds = matches!(tag, "image" | "feImage");
        for a in node.attributes() {
            let value = a.value().trim_start();
            if embeds && a.name() == "href" {
                unpacked = unpacked.saturating_add(embedded(a.value())?);
                if unpacked > ImageDecodeLimits::default().max_image_bytes {
                    return Err(BIG);
                }
            }
            let costly = COSTS.iter().any(|(element, name, most)| {
                *element == tag
                    && *name == a.name()
                    && value
                        .split([' ', ','])
                        .any(|n| n.parse::<f32>().is_ok_and(|n| n > *most))
            });
            if costly {
                return Err(UNSAFE);
            }
        }
    }
    let drawn = weigh(document.root_element(), &ids, &mut HashMap::new(), 0)?;
    Ok((text, drawn))
}

/// The bytes of pixels the picture embedded at `href` unpacks to, from its header alone; 0 for no embedded one
/// (nothing outside the file is read). Read as the renderer reads an address, or `DATA:` would pass unseen.
fn embedded(href: &str) -> Result<u64, &'static str> {
    let Ok(url) = DataUrl::process(href) else {
        return Ok(0);
    };
    let mime = url.mime_type();
    if !(EMBEDS.iter()).any(|(t, s)| mime.type_ == *t && mime.subtype == *s) {
        return Err(UNSAFE);
    }
    let (data, _) = url.decode_to_vec().map_err(|_| UNREAD)?;
    let (w, h) = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .ok_or(UNREAD)?;
    Ok((u64::from(w) * u64::from(h)).saturating_mul(4))
}

/// The elements `node` draws: itself, its children, and what a `<use>` shows, each time it shows it. A `<use>` that
/// leads back to itself runs into the depth limit.
fn weigh<'a>(
    node: Node<'a, 'a>,
    ids: &HashMap<&str, Node<'a, 'a>>,
    known: &mut HashMap<NodeId, u64>,
    deep: usize,
) -> Result<u64, &'static str> {
    if deep > MOST_DEEP {
        return Err(BIG);
    }
    if let Some(n) = known.get(&node.id()) {
        return Ok(*n);
    }
    let used = (node.tag_name().name() == "use")
        .then(|| node.attributes().find(|a| a.name() == "href"))
        .flatten()
        .and_then(|a| ids.get(a.value().strip_prefix('#')?))
        .copied();
    let mut sum = 1u64;
    for child in node.children().filter(Node::is_element).chain(used) {
        sum = sum.saturating_add(weigh(child, ids, known, deep + 1)?);
        if sum > MOST_DRAWN {
            return Err(BIG);
        }
    }
    known.insert(node.id(), sum);
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_checked_before_it_is_drawn() {
        let svg = |body: &str| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'>{body}</svg>")
        };
        let deep = |n: usize| svg(&("<g>".repeat(n) + &"</g>".repeat(n)));
        let element = |href: &str| format!("<image width='8' height='8' href='{href}'/>");
        let image = |href: &str| svg(&element(href));
        let inside = |png: &str| element(&format!("data:image/png;base64,{png}"));
        let picture = |png: &str| svg(&inside(png));
        // PNGs that say 1x1, 20000x20000 and 9000x9000 pixels.
        const ONE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABpfZFQAAAAABJRU5ErkJggg==";
        const HUGE: &str = "iVBORw0KGgoAAAANSUhEUgAATiAAAE4gCAYAAADjcEY5AAAADUlEQVR4nGNgYGBgAAAABQABpfZFQAAAAABJRU5ErkJggg==";
        const LARGE: &str = "iVBORw0KGgoAAAANSUhEUgAAIygAACMoCAYAAABt1XK6AAAADUlEQVR4nGNgYGBgAAAABQABpfZFQAAAAABJRU5ErkJggg==";
        // Each names the one before it ten times: ten to the eighth elements from a few lines.
        let bomb: String = (1..9)
            .map(|i| {
                let uses = format!("<use href='#a{}'/>", i - 1).repeat(10);
                format!("<g id='a{i}'>{uses}</g>")
            })
            .collect();
        // name, the file, what is said (the elements drawn, or why not)
        let rows: Vec<(&str, Vec<u8>, Result<u64, &str>)> = vec![
            ("plain", svg("<rect/>").into(), Ok(2)),
            (
                "used twice",
                svg("<rect id='r'/><use href='#r'/>").into(),
                Ok(4),
            ),
            ("deep", deep(10).into(), Ok(11)),
            ("too deep", deep(200).into(), Err(BIG)),
            ("far too deep", deep(100_000).into(), Err(BIG)),
            (
                "use bomb",
                svg(&format!("<g id='a0'><rect/></g>{bomb}")).into(),
                Err(BIG),
            ),
            (
                "use of itself",
                svg("<g id='a'><use href='#a'/></g>").into(),
                Err(BIG),
            ),
            (
                "too long",
                svg(&" ".repeat(MOST_SVG_BYTES)).into(),
                Err(BIG),
            ),
            ("packed", vec![0x1f, 0x8b, 8, 0], Err(UNREAD)),
            ("not xml", b"<svg".to_vec(), Err(UNREAD)),
            ("a picture inside", picture(ONE).into(), Ok(2)),
            ("no picture at all", picture("AAAA").into(), Err(UNREAD)),
            // 1.6 GB unpacked; and 324 MB twice, more together than one decode may take.
            ("a huge picture inside", picture(HUGE).into(), Err(BIG)),
            (
                "too much between them",
                svg(&inside(LARGE).repeat(2)).into(),
                Err(BIG),
            ),
            ("a file outside", image("/etc/hostname").into(), Ok(2)),
            (
                "a drawing inside",
                image("data:image/svg+xml;base64,AAAA").into(),
                Err(UNSAFE),
            ),
            (
                "an unnamed one inside",
                image("data:text/plain,&lt;svg/&gt;").into(),
                Err(UNSAFE),
            ),
            (
                "a drawing inside, shouted",
                image("DATA:image/svg+xml;base64,AAAA").into(),
                Err(UNSAFE),
            ),
            (
                "endless noise",
                svg("<filter><feTurbulence numOctaves='1000000000'/></filter>").into(),
                Err(UNSAFE),
            ),
        ];
        for (name, bytes, want) in rows {
            assert_eq!(checked(&bytes).map(|(_, n)| n), want, "{name}");
        }
    }
}

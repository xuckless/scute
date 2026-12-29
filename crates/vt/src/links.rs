//! Links written as plain text: a URL or a file path (with `:line:col`) under a column of a row.

/// What ends a link: a sentence's trailing punctuation, not part of the address.
const TRAILING: &[char] = &['.', ',', ';', ':', '!', '?', ')', ']', '}', '>', '\'', '"'];
/// What opens a path written in the open.
const PATH_STARTS: &[&str] = &["/", "~/", "./", "../", "~\\", ".\\", "..\\"];

/// What a link never runs across.
pub(crate) fn edge(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`')
}

/// The URL (starting with one of `schemes`, such as `https://`) or path in `text` covering its char `col`.
pub fn detect(text: &str, col: usize, schemes: &[String]) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.get(col).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    let start = chars[..col]
        .iter()
        .rposition(|&c| edge(c))
        .map_or(0, |i| i + 1);
    let end = chars[col..]
        .iter()
        .position(|&c| edge(c))
        .map_or(chars.len(), |i| col + i);
    let word: String = chars[start..end].iter().collect();
    let word = word.trim_end_matches(TRAILING);
    let link = schemes.iter().any(|s| word.starts_with(s.as_str()))
        || PATH_STARTS.iter().any(|p| word.starts_with(p))
        // A Windows drive: `C:\` or `C:/`.
        || matches!(word.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic());
    (link && word.chars().count() > col - start && word.len() > 2).then(|| word.to_owned())
}

/// A path with its `:line:col` (as compilers print them) split off.
pub fn path_and_place(link: &str) -> (&str, Option<u32>, Option<u32>) {
    // A URL's `:port` is not a line: only what follows a path can be one.
    if link
        .split_once("://")
        .is_some_and(|(_, rest)| !rest.contains('/'))
    {
        return (link, None, None);
    }
    let mut parts = link.rsplitn(3, ':');
    let last = parts.next().unwrap_or(link);
    let mid = parts.next();
    let first = parts.next();
    let num = |s: &str| s.parse::<u32>().ok();
    match (first, mid.and_then(num), num(last)) {
        (Some(path), Some(line), Some(col)) => (path, Some(line), Some(col)),
        _ => match (mid, num(last)) {
            (Some(_), Some(line)) => (
                link.rsplit_once(':').map_or(link, |(p, _)| p),
                Some(line),
                None,
            ),
            _ => (link, None, None),
        },
    }
}

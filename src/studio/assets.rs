//! The editor files embedded at build time from `studio/web/dist` (see `build.rs`). Empty when it was not built.

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub(crate) type Table<'a> = &'a [(&'a str, &'a [u8])];

/// The content type for a file name, by extension.
fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The bytes and content type of `path` (relative to `dist`, as `assets/index-ab12.js`) in `table`.
pub(crate) fn get_in<'a>(table: Table<'a>, path: &str) -> Option<(&'a [u8], &'static str)> {
    let (_, bytes) = table.iter().find(|(p, _)| *p == path)?;
    Some((bytes, content_type(path)))
}

/// The bytes and content type of an embedded file.
pub fn get(path: &str) -> Option<(&'static [u8], &'static str)> {
    get_in(ASSETS, path)
}

/// True when the editor was built before this binary.
pub fn present() -> bool {
    get("index.html").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_by_extension() {
        for (name, want) in [
            ("a.html", "text/html; charset=utf-8"),
            ("a.js", "text/javascript; charset=utf-8"),
            ("a.css", "text/css; charset=utf-8"),
            ("a.svg", "image/svg+xml"),
            ("a.png", "image/png"),
            ("a.woff2", "font/woff2"),
            ("a.json", "application/json"),
            ("a.bin", "application/octet-stream"),
            ("noext", "application/octet-stream"),
        ] {
            assert_eq!(content_type(name), want, "{name}");
        }
    }

    #[test]
    fn lookup_is_exact() {
        let t: Table = &[("index.html", b"<p>"), ("assets/a.js", b"1")];
        assert_eq!(
            get_in(t, "assets/a.js"),
            Some((&b"1"[..], "text/javascript; charset=utf-8"))
        );
        assert_eq!(get_in(t, "index.html").unwrap().0, b"<p>");
        assert_eq!(get_in(t, "assets"), None);
        assert_eq!(get_in(t, "../index.html"), None);
        assert_eq!(get_in(&[], "index.html"), None);
    }

    #[test]
    fn present_follows_the_embedded_index() {
        assert_eq!(present(), ASSETS.iter().any(|(p, _)| *p == "index.html"));
    }

    /// Cargo reuses the build script output when the crate moves, so it must hold no path of this checkout.
    #[test]
    fn embedded_paths_follow_the_crate() {
        let src = include_str!(concat!(env!("OUT_DIR"), "/assets.rs"));
        let absolute = format!("include_bytes!(\"{}", env!("CARGO_MANIFEST_DIR"));
        assert!(!src.contains(&absolute), "{src}");
    }
}

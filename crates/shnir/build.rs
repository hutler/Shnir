use std::{env, fs, path::Path};
fn embed(dir: &Path, root: &Path, out: &mut String) {
    if !dir.exists() {
        return;
    }
    for e in fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            embed(&path, root, out);
            continue;
        }
        let ty = match path.extension().and_then(|s| s.to_str()) {
            Some("css") => "text/css",
            Some("js") => "text/javascript",
            Some("html") => "text/html; charset=utf-8",
            Some("svg") => "image/svg+xml",
            Some("woff2") => "font/woff2",
            Some("png") => "image/png",
            Some("ico") => "image/x-icon",
            _ => continue,
        };
        let url = format!(
            "/{}",
            path.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        );
        out.push_str(&format!(
            "{url:?} => Some(({ty:?},include_bytes!({:?}))),",
            path.canonicalize().unwrap()
        ));
    }
}
fn main() {
    let dir = Path::new("../../web/dist");
    println!("cargo:rerun-if-changed=../../web/dist");
    let mut s =
        "fn asset(path:&str)->Option<(&'static str,&'static [u8])>{match path {".to_string();
    embed(dir, dir, &mut s);
    s.push_str("_=>None}}");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("assets.rs"),
        s,
    )
    .unwrap();
}

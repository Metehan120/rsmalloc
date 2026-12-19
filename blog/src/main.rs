//! Tiny static blog generator. Write Markdown in `posts/`, run `build`, publish `dist/`.
//!
//! Post format:
//!
//! ```text
//! ---
//! title: My post
//! date: 2026-12-20
//! summary: One line shown on the index page.
//! draft: true        # optional; drafts are skipped
//! ---
//! Markdown body...
//! ```

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use pulldown_cmark::{Options, Parser, html};

const CSS: &str = include_str!("style.css");

struct Post {
    slug: String,
    title: String,
    date: String,
    summary: String,
    body_html: String,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn parse_post(path: &Path) -> Result<Option<Post>, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let raw = raw.replace("\r\n", "\n");
    let slug = path.file_stem().unwrap().to_string_lossy().to_string();

    let rest = raw
        .strip_prefix("---\n")
        .ok_or_else(|| format!("{}: missing `---` front matter", path.display()))?;
    let (front, body) = rest
        .split_once("\n---\n")
        .or_else(|| rest.strip_suffix("\n---").map(|f| (f, "")))
        .ok_or_else(|| format!("{}: front matter is not closed with `---`", path.display()))?;

    let (mut title, mut date, mut summary, mut draft) =
        (String::new(), String::new(), String::new(), false);
    for line in front.lines().filter(|l| !l.trim().is_empty()) {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| format!("{}: bad front matter line `{line}`", path.display()))?;
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "title" => title = v,
            "date" => date = v,
            "summary" => summary = v,
            "draft" => draft = v == "true",
            other => eprintln!("warning: {}: unknown key `{other}`", path.display()),
        }
    }
    if draft {
        return Ok(None);
    }
    if title.is_empty() || date.is_empty() {
        return Err(format!("{}: `title` and `date` are required", path.display()));
    }

    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut body_html = String::new();
    html::push_html(&mut body_html, Parser::new_ext(body, opts));

    Ok(Some(Post { slug, title, date, summary, body_html }))
}

fn page(title: &str, root: &str, content: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>{}</title><link rel=\"stylesheet\" href=\"{root}style.css\"></head><body>\
<header><a href=\"{root}index.html\">metehan // systems</a></header>\
<main>{content}</main></body></html>\n",
        escape(title)
    )
}

fn build(root: &Path) -> Result<(), String> {
    let dist = root.join("dist");
    let _ = fs::remove_dir_all(&dist);
    fs::create_dir_all(dist.join("posts")).map_err(|e| e.to_string())?;

    let mut posts = Vec::new();
    let entries = fs::read_dir(root.join("posts")).map_err(|e| format!("posts/: {e}"))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "md") {
            posts.extend(parse_post(&path)?);
        }
    }
    posts.sort_by(|a, b| b.date.cmp(&a.date).then(a.slug.cmp(&b.slug)));

    let mut index = String::from("<h1>Posts</h1><ul class=\"posts\">");
    for p in &posts {
        let content = format!(
            "<article><h1>{}</h1><p class=\"meta\">{}</p>{}</article>",
            escape(&p.title),
            escape(&p.date),
            p.body_html
        );
        fs::write(
            dist.join("posts").join(format!("{}.html", p.slug)),
            page(&p.title, "../", &content),
        )
        .map_err(|e| e.to_string())?;
        index.push_str(&format!(
            "<li><a href=\"posts/{}.html\">{}</a><span class=\"meta\">{}</span><p>{}</p></li>",
            p.slug,
            escape(&p.title),
            escape(&p.date),
            escape(&p.summary)
        ));
    }
    index.push_str("</ul>");
    fs::write(dist.join("index.html"), page("Blog", "", &index)).map_err(|e| e.to_string())?;
    fs::write(dist.join("style.css"), CSS).map_err(|e| e.to_string())?;
    println!("built {} post(s) -> {}", posts.len(), dist.display());
    Ok(())
}

fn new_post(root: &Path, name: &str) -> Result<(), String> {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        return Err("give the post a name, e.g. `new \"Why RSEQ\"`".into());
    }
    let path = root.join("posts").join(format!("{slug}.md"));
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let date = std::process::Command::new("date")
        .arg("+%F")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "YYYY-MM-DD".into());
    let text = format!("---\ntitle: {name}\ndate: {date}\nsummary: \ndraft: true\n---\n\nWrite here.\n");
    fs::write(&path, text).map_err(|e| e.to_string())?;
    println!("created {} (draft; remove `draft: true` to publish)", path.display());
    Ok(())
}

fn main() -> ExitCode {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("build") => build(&root),
        Some("new") => new_post(&root, &args[1..].join(" ")),
        _ => Err("usage: blog build | blog new \"Post title\"".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

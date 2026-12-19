# Blog

Write Markdown, get a static site. No HTML needed.

```sh
cargo run --manifest-path blog/Cargo.toml -- new "Post title"   # creates blog/posts/post-title.md (draft)
cargo run --manifest-path blog/Cargo.toml -- build              # writes blog/dist/
python3 -m http.server -d blog/dist 8000                        # preview at http://localhost:8000
```

Each post starts with front matter:

```text
---
title: My post
date: 2026-12-20
summary: One line shown on the index page.
draft: true        # optional; remove to publish
---
```

Tables, footnotes, strikethrough and task lists are supported. `dist/` is plain static files, so you can host it anywhere. Pushes to `main` that touch `blog/` publish it to GitHub Pages automatically (`.github/workflows/blog.yml`). Once, in the repo settings, set **Pages → Source** to **GitHub Actions**.

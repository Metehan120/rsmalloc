---
title: Reviving RSMalloc
date: 2026-12-20
summary: Why a sunsetted allocator came back, and what correctness-first means for it.
---

RSMalloc is back, driven by a real workload: a media-heavy client whose memory
pressure other allocators couldn't handle.

- Correctness before performance
- No deadlines, no benchmark race

```rust
#[global_allocator]
static GLOBAL: RSMalloc = RSMalloc::new_default();
```

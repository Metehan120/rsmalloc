---
title: Why I revived RSMalloc
date: 2026-12-20
summary: I sunsetted my allocator on November 12. About five weeks later, ZanUI needed it. Here's what changed, and what I'm doing differently this time.
---

On November 12, RSMalloc's README said the project was sunset. I had school, I wanted
time with family and friends, and I'd stopped believing a hobby allocator was worth
what it cost me. I meant it.

Then ZanUI happened.

## The reason: ZanUI

[ZanUI](https://github.com/Metehan120/zanui) is a desktop app I'm building for finding
anime and manga, tracking a library, and reading manga in the same window. It's written
in Rust and renders through [Yoru](https://github.com/metehan120/yoru), my own
retained-mode GUI framework on top of `wgpu`. There's no WebView and no bundled browser
engine.

That makes it a media-heavy program. It pulls artwork from AniList and keeps it in a
disk cache and a resident image budget. It opens CBZ/ZIP archives and image folders,
buffers pages ahead of the reader, and switches between paged and continuous webtoon
layouts. Allocation sizes swing from tiny UI objects to large decoded images, and
the mix changes the moment you open a chapter or scroll a shelf of posters.

ZanUI was on mimalloc. It struggled with that workload. So I switched ZanUI's default
allocator to RSMalloc, and that change is the whole reason this post exists: I was now shipping my own allocator inside another
project, and I had told the world it was unmaintained.

That didn't add up. So RSMalloc is back.

## What "back" means

I'm not reviving it to win anything.

- **No rushing.** I never promised deadlines, but I used to push releases out fast so the project wouldn’t be forgotten. Not anymore. It moves when it’s ready.
- **No more sunsets.** RSMalloc stays maintained from here on, without deadline
  promises. Critical security issues, like a CVE, are the exception and get fixed first.
- **No race against mimalloc or anyone else.** I'm not chasing a benchmark ranking.
- **Correctness before performance.** If a change is faster but harder to reason about
  or less safe, I take the slower, correct version.

I'm also still a student, so the pace will be uneven. I'd rather say that up front.

## Where the work is going

RSMalloc is big for a hobby allocator. It has per-CPU RSEQ caches, transfer caches,
pending-span queues, a segmented-bitmap backend for large allocations, NUMA-aware
placement, and a background trimmer. Working on ZanUI made me realize how much
machinery that really is, and that's both the appeal and the risk.

The first change is already made. The allocator used to size its transfer batches from
sampled inventory alone. I removed that policy and made the confidence-based one the
only one. It sizes requests from what the cache actually handed back, so short fills
make it back off and sustained full fills let it grow. The goal is an allocator that
adapts when supply tightens, which is what a media-heavy app does to it.

What it still doesn't do is look at memory pressure directly. Batch sizes follow
demand, not RSS or cached address space. Making the feedback pressure-aware is the next
real piece of design work, and I'd rather get that right than get it fast.

## What I'm leaving alone

The free path reads metadata before it checks ownership. That's a known soft spot, and
the README says so. I'm leaving it as it is for now and focusing on the adaptive
feedback first.

## Caveats

RSMalloc is alpha, and I want to be precise about what that means. It doesn't mean
unstable: it's stable enough to power a real app, and it powers ZanUI. It means
performance bugs, correctness bugs, and stability bugs can still coexist with that. So
it's usable, but it shouldn't be trusted blindly. Test it on your own workload and keep
a fallback. The API isn't settled yet either, so expect breaking changes between
releases and pin an exact version, the way ZanUI does. It only supports Linux on `x86_64` with working libc RSEQ registration, and
ZanUI falls back to the system allocator everywhere else. If you
want a different allocator in ZanUI, the build flags are in its `BUILDING.md`.

If you find a bug, a correctness hole, or a workload that makes it fall over, I'd like
to hear about it. That's more useful to me right now than a faster number.

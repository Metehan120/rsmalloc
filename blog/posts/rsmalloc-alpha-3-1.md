---
title: RSMalloc Alpha 3.1
date: 2026-12-21
summary: First point release since the revival. Bug fixes from the audit.
draft: true
---

First point release since the revival. It fixes the bugs found during the audit, mainly
`realloc` in non-preload builds. No API changes.

RSMalloc won't be sunset again. It stays maintained, without deadline promises, except
for critical security issues like a CVE.

## Fixes

- **`realloc`**: `GlobalAlloc::realloc` ignored the layout and guessed alignment from
  the pointer address, so ordinary reallocs went through `memalign` (2000/2000 in my
  test, now 0).
- **NUMA**: `mbind` got an off-by-one node count, so every call failed with `EINVAL`.
  NUMA placement never actually worked.
- **`calloc` on large allocations**: zeroed fresh memory anyway. A zeroed 32 MiB buffer
  raised RSS from 3 MB to 35 MB. Now it stays at 3 MB.
- **`calloc` on trimmed small blocks**: zeroed the whole block and faulted the trimmed
  pages back in. Now only the edges are zeroed (34 MB vs 81 MB in my test).
- Pending queue mmap failure is now fatal instead of silently dropping spans.
- `abort-on-rseq-failure` also catches CPU ID `-2`.
- Compile-time check that `Header::next` is at offset 0.
- Preload: `aligned_alloc` accepts sizes that aren't a multiple of the alignment, like
  glibc.
- Fixed mmap accounting at startup.

## Predictor

The confidence-based predictor is now the only transfer policy. `confidence-predictor`
is kept as an empty feature so existing builds still compile.

## Next release

- 32 MiB allocations take a 64 MiB slot because of the header.
- Shrinking a large allocation doesn't release memory.
- Pressure-aware feedback.

## Upgrading

Use `0.3.1-alpha`. Still alpha: test it on your workload and keep a fallback.

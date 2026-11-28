# 0017. Siftshot is dual-licensed MIT OR Apache-2.0

- Status: accepted, 2026-11-27 (owner's decision)

## Context

Siftshot was MIT. The owner asked for a dual licence. The Rust ecosystem's convention is "MIT OR Apache-2.0":
users may pick either; Apache-2.0 adds an explicit patent grant and contribution terms. The question came up while
choosing a face-recognition model: InsightFace/ArcFace weights are licensed for non-commercial research only, and
that restriction belongs to the weights, so no licence on siftshot changes it.

## Decision

- `LICENSE-MIT` and `LICENSE-APACHE`; `license = "MIT OR Apache-2.0"` in the workspace; the frontend's package.json
  `(MIT OR Apache-2.0)`; both texts ship beside the app with THIRD_PARTY_NOTICES.md (`xtask oss::ship`).
- Contributions are dual-licensed the same way unless stated otherwise (CONTRIBUTING.md).
- Third-party components keep their own licences. Non-commercial models (e.g. InsightFace) are never bundled,
  hosted or downloaded by default; at most an opt-in component the user accepts and downloads from its publisher.

## Consequences

- Dependencies stay permissive (deny.toml); GPL tools stay separate downloads run as programs.

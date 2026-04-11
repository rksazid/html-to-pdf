# Snapshot Workflow

This document defines how to refresh corpus regression snapshots safely when fixture behavior changes intentionally.

## Scope

Snapshot sources:

- `fixtures/corpus/manifest.json`
- `fixtures/corpus/regression-snapshots.json`

Snapshot tests:

- `corpus_inspect_matches_regression_snapshots`
- `corpus_paginate_matches_regression_snapshots`
- `corpus_render_matches_regression_snapshots`
- `corpus_manifest_cases_are_covered_by_inspect_snapshots`
- `corpus_render_coverage_is_complete`

## Refresh Procedure

1. Update or add fixture HTML files in `fixtures/corpus/`.
2. Ensure each fixture case is listed in `fixtures/corpus/manifest.json` with an `id`, `path`, `expected_mode`, `must_detect`, and `fixture_class`.
3. Capture `inspect` output signatures with:

```bash
cargo run -p html2pdf-cli -- inspect <fixture-path> <absolute-base-url>
```

4. Capture `paginate` output signatures with:

```bash
cargo run -p html2pdf-cli -- paginate <fixture-path> <absolute-base-url>
```

5. Capture render fingerprints with:

```bash
cargo run -p html2pdf-cli -- render <fixture-path> /tmp/<id>.pdf <absolute-base-url>
shasum -a 256 /tmp/<id>.pdf
wc -c /tmp/<id>.pdf
```

6. Update `fixtures/corpus/regression-snapshots.json`:
   - `inspect`: mode, pipeline length, sorted feature kinds, asset count, issue levels, compatibility score/counts
   - `paginate`: page count, flow height, used heights, first page top-level names
   - `render`: byte length and sha256
   - `render_exclusions`: any fixture not covered by render must have an exclusion with a reason
7. Run verification:

```bash
cargo test -p html2pdf-core corpus_manifest_cases_are_covered_by_inspect_snapshots
cargo test -p html2pdf-core corpus_inspect_matches_regression_snapshots
cargo test -p html2pdf-core corpus_paginate_matches_regression_snapshots
cargo test -p html2pdf-core corpus_render_matches_regression_snapshots
cargo test -p html2pdf-core corpus_render_coverage_is_complete
cargo test
```

## Render Coverage Contract

Every fixture in the manifest must either:
- Have a render snapshot (byte length + sha256), OR
- Be listed in `render_exclusions` with a non-empty `reason`

Valid exclusion reasons:
- Depends on remote assets that cannot be vendored locally
- Blocked by engine policy (scripts, canvas, grid, etc.)
- Nondeterministic output due to timestamp or random metadata

Do NOT exclude a fixture simply because it is inconvenient to snapshot.

## Acceptance Rules

- Never refresh snapshots to hide unexpected regressions.
- Only refresh snapshots when output changes are intentional and reviewed.
- Keep `feature_kinds` entries sorted for stable diffs.
- Any new manifest case must be present in `inspect` snapshots.
- Any `paginate` or `render` snapshot must reference an existing manifest case.
- Normalize any unstable PDF metadata before snapshotting rather than weakening assertions.

## Review Checklist

- Feature support changes are reflected in `docs/COMPATIBILITY.md`.
- Snapshot diffs match intended rendering changes.
- Compatibility scores are updated when feature support changes.
- Full test suite passes after snapshot updates.

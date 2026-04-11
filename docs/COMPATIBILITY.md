# Compatibility Contract

## Supported target in current development

- static HTML documents
- inline and external CSS with cascade and selector matching
- local and remote assets when policy allows
- TrueType web fonts via `@font-face` (WOFF decoded, WOFF2 via external tooling)
- local font lookup via `local()` when `local_font_paths` is configured
- inline SVG (rasterized via resvg)
- raster images (JPEG, PNG)
- print CSS (`@media print`)
- block, inline, and flex layout
- scoped table layout with colspan, rowspan, content-aware column sizing, and collapsed borders
- fixed positioning for page overlays (headers/footers)
- absolute positioning with inset anchoring
- relative positioning offsets
- page break controls (`break-before`, `break-after`, `break-inside: avoid`)
- keep-together pagination for atomic blocks, images, and simple flow containers
- repeated `thead`/`tfoot` rows on continuation pages with reserved body space
- rowspan group keep-together across page boundaries
- basic box painting for backgrounds, borders, and text color

## Deferred

- advanced table fragmentation for complex overlapping rowspan/colspan matrices
- transforms with browser-level fidelity
- forms and interactive widgets
- full flex wrap edge cases

## Explicitly out of scope for v1

- full SPA rendering
- hydration-based framework output
- canvas and WebGL fidelity
- Shadow DOM and custom element parity
- browser-extension or browser-plugin behavior

## Planning levels

### Ready

The input only uses features inside the current support envelope.

### Conditional

The input uses features that are supported but may degrade for complex cases
(e.g., web fonts that depend on external loading).

### Blocked

The input uses features outside the project scope or beyond the current
execution policy (e.g., scripts with `allow_scripts` disabled, grid, canvas).

## Compatibility scoring

The engine computes a per-document compatibility score at two stages:

1. **Inspect (provisional):** Score computed from inline HTML/CSS features only.
   External stylesheets have not been loaded yet, so the score may undercount
   partial or unsupported features.

2. **Prepare (final):** Score upgraded once external stylesheets are resolved
   and parsed. This score reflects the full set of detected features.

The score is a weighted value between 0.0 and 1.0 where:
- 1.0 = all detected features fully supported
- 0.0 = all detected features unsupported

The summary includes:
- Overall score
- Counts by support level (supported, partial, unsupported, ignored)
- Top 3 properties most likely to affect fidelity, with reasons

## Current feature classification

| Feature | Support level | Notes |
| --- | --- | --- |
| External CSS | Supported | Full cascade and selector matching |
| Inline styles | Supported | All recognized properties applied |
| Remote images | Supported | Policy-gated (AllowRemote / LocalOnly) |
| SVG | Supported | Rasterized via resvg |
| `@media print` | Supported | Applied during style computation |
| Data URIs | Supported | Decoded inline |
| Tables | Partial | Basic rowspan/colspan; complex overlapping spans may degrade |
| Flexbox | Partial | Row/column with wrap, grow, shrink, gap, alignment |
| Web fonts | Partial | TrueType + WOFF; WOFF2 needs external `woff2_decompress` |
| Fixed positioning | Partial | Page overlays work; stacking context may differ from browsers |
| Grid | Partial | Fixed/fr/auto tracks, auto-placement, explicit placement, spanning |
| Inline script | Unsupported | Requires `allow_scripts` opt-in |
| External script | Unsupported | Requires `allow_scripts` + `allow_external_scripts` |
| Canvas | Unsupported | Out of scope |
| Shadow DOM | Unsupported | Out of scope |
| Custom elements | Unsupported | Out of scope |

## Fixture classes

The corpus manifest classifies each test case by fixture class:

| Class | Description |
| --- | --- |
| `simple_print` | Static documents with text, images, basic CSS |
| `tabular_report` | Table-heavy reports with headers, footers, pagination |
| `flex_sheet` | Flex layout for cards, summaries, dashboards |
| `scripted_app` | Documents requiring JavaScript (blocked by default) |

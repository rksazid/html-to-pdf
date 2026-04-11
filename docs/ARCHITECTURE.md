# Architecture

## Positioning

This project is a browserless print engine, not a browser clone.

The rendering contract starts with scoped HTML documents and expands only when a feature can be supported predictably.

## System goals

- deterministic rendering
- bounded resource usage
- explicit feature support
- strong offline and server-side operability
- library-first API with a simple CLI

## Non-goals for early phases

- arbitrary client-side application rendering
- full browser API emulation
- canvas or WebGL fidelity
- Shadow DOM parity
- pixel-exact Chrome output

## Pipeline

1. Input loading
2. Asset resolution
3. HTML parsing
4. CSS parsing
5. Optional script execution
6. Style computation
7. Formatting tree construction
8. Layout
9. Pagination
10. Paint list generation
11. PDF emission

## Regression snapshot contract

Corpus-level inspect, paginate, and render signatures are versioned in `fixtures/corpus/regression-snapshots.json`.

Use `docs/SNAPSHOT_WORKFLOW.md` to refresh snapshots intentionally and keep fixture coverage aligned with `fixtures/corpus/manifest.json`.

## Initial repository structure

### html2pdf-core

Owns:

- engine configuration
- render request model
- feature detection
- compatibility planning
- pipeline stage definitions
- rendering error model

### html2pdf

Owns:

- stable public facade
- future semver-safe API surface

### html2pdf-cli

Owns:

- input file loading
- inspect command
- render and debug commands

## Evolution path

### Phase 0

- scope definition
- compatibility matrix
- planning engine
- seed corpus

### Phase 1

- HTML parser
- stylesheet loader
- style model
- block and inline layout
- pagination
- basic PDF backend
- basic raster image support
- inline SVG support
- base PDF font selection from computed CSS families and emphasis
- `@font-face` parsing with prepare-time TrueType, WOFF, and scoped tool-backed WOFF2 loading, scoped `local()` font lookup, plus PDF embedding, character-range subsetting, and non-essential sfnt table pruning
- forced page breaks and `break-inside: avoid` handling during layout
- scoped table layout for simple row and cell structures with visual rowspan spanning, content-aware column sizing, basic collapsed-border resolution with row-edge participation, `tfoot` ordering after body rows, rowspan-group keep-together across page boundaries, keep-together checks that account for repeated header/footer body space, and basic rowspan continuation across page fragments
- scoped flex layout for row and column containers with basic wrapping, wrapped-row `align-content`, `flex-basis`, row-axis `flex-shrink`, column-axis flex grow/shrink, `align-self`, cross-axis stretch, separate `row-gap`/`column-gap`, and distributed `space-around`/`space-evenly` alignment
- scoped fixed positioning for repeated page overlays, absolute positioning with inset anchoring inside block and flex containers, and relative positioning offsets for flow-participating block, flex, table, and replaced-element nodes
- keep-together pagination for atomic blocks and simple flow containers that fit on the next page
- continuation fragments that omit empty container boxes when no child content participates on a page
- repeated table header rows on continuation pages with reserved continuation-page body space
- repeated table footer rows on continuation pages with reserved footer space
- basic box painting for backgrounds, borders, and text color during PDF emission

### Phase 2

- glyph-level font-file subsetting
- controlled JavaScript execution
- only then consider broader positioning semantics such as stacking and containing-block behavior

### Phase 3

- controlled JavaScript runtime
- DOM mutation hooks before layout
- fetch and timeout policy

### Phase 4

- glyph-level font-file subsetting
- incremental caches
- regression automation
- quality benchmarking against Chrome output for the supported subset

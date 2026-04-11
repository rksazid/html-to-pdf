# html-to-pdf

`html-to-pdf` is a browserless HTML-to-PDF engine project.

The initial goal is not Chrome parity for arbitrary websites. The initial goal is a deterministic print-first engine for scoped HTML documents with a clear compatibility contract.

## Current status

Phase 1 static rendering work is in progress.

This repository currently contains:

- the feasibility research note
- the Phase 0 architecture and compatibility docs
- a Rust workspace scaffold
- a planning engine that inspects HTML inputs and classifies them by detected feature usage
- a prepared-document layer that resolves asset URLs and loads external stylesheets
- a parsed style-model layer that turns stylesheet inputs into structured rules and declarations
- a continuous block and inline layout engine for print-first documents
- a paginated document stage that fragments continuous layout into page-local fragments
- a basic PDF backend that emits text-first PDFs from paginated layout output
- basic raster image preparation, layout, and PDF painting for local or fetched image assets
- inline SVG rasterization, layout, and PDF painting for scoped SVG content
- typography-aware PDF font selection across serif, sans-serif, and monospace base fonts
- prepare-time `@font-face` parsing, TrueType, WOFF, and scoped tool-backed WOFF2 font loading, scoped `local()` font lookup, embedded PDF font objects, PDF character-range subsetting, and non-essential sfnt table pruning for embedded fonts
- print-oriented page break controls for `break-before`, `break-after`, and `break-inside: avoid`
- scoped table layout for rows, cells, basic colspan handling, visual rowspan spanning, content-aware or explicit column sizing, basic collapsed-border resolution with row-edge participation, `tfoot` placement after body rows, paged rowspan keep-together when the spanned group fits, rowspan keep-together that accounts for repeated header/footer body space, and basic rowspan continuation when a visible span must cross pages
- scoped flex layout for row and column containers with basic wrapping, wrapped-row `align-content`, `flex-basis`, row-axis `flex-shrink`, column-axis flex grow/shrink, `align-self`, cross-axis stretch, separate `row-gap` and `column-gap`, distributed `space-around`/`space-evenly` alignment, and basic alignment
- scoped fixed positioning for repeated page headers and footers with `top`/`bottom` offsets, absolute positioning with inset anchoring inside block and flex containers, and relative positioning offsets for block, flex, table, and replaced-element nodes
- keep-together pagination for atomic blocks, block images, and simple multi-block containers that fit on the next page
- continuation-fragment pagination that omits empty padding-only container fragments and trims fragments to participating child content
- repeated table header rows on continuation pages for tables with `thead`, including reserved continuation-page space so repeated headers do not silently overflow later rows
- repeated table footer rows on continuation pages for tables with `tfoot`, including reserved footer space so continued body rows do not overlap footer clones
- basic box painting for `background`, `background-color`, borders, and text color in the PDF backend
- table-aware pagination with rowspan group analysis, legal break-point detection, and reserved header/footer space on continuation pages
- truthful fallback detection for complex overlapping rowspan/colspan span matrices
- per-document compatibility scoring with two-stage evaluation (provisional at inspect, final at prepare), weighted support levels, and ranked risk reporting
- fixture-class taxonomy for corpus cases (simple_print, tabular_report, flex_sheet, scripted_app)
- render fingerprint coverage for all eligible corpus fixtures with explicit exclusion policy
- glyph-level font-file subsetting that selectively keeps only used glyph IDs with remapping, composite glyph dependency resolution, and rebuilt glyf/loca/hmtx/cmap/maxp tables
- controlled script execution with execution timeout, string concatenation in document.write, innerHTML assignment extraction, script result tracking, and skip-reason reporting
- scoped CSS Grid layout for fixed/fr/auto track sizing, row-major auto-placement, explicit grid-column/grid-row positioning, column/row spanning, and gap support
- a small corpus of example documents for compatibility work

## Workspace layout

- `crates/html2pdf-core`: core types, planning engine, compatibility analysis
- `crates/html2pdf`: public library facade
- `crates/html2pdf-cli`: command-line interface
- `docs`: architecture, roadmap, compatibility contract
- `docs/SNAPSHOT_WORKFLOW.md`: how to refresh inspect/paginate/render corpus snapshots safely
- `fixtures/corpus`: seed corpus for regression and capability planning

## Recommended build order

1. Keep the compatibility matrix honest and narrow.
2. Build static document rendering before JavaScript execution.
3. Add layout features incrementally.
4. Add controlled scripting only after pagination and painting are stable.

## Snapshot maintenance

Use [`docs/SNAPSHOT_WORKFLOW.md`](docs/SNAPSHOT_WORKFLOW.md) when fixture behavior changes intentionally and regression snapshots need to be updated.

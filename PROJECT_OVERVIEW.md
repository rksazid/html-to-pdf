# html-to-pdf — Project Context

## Project Overview

A **browserless HTML-to-PDF rendering engine** written in Rust. Converts HTML documents to PDF without requiring a headless browser (Chrome/Chromium). Targets **print-first, deterministic rendering** for scoped HTML documents — invoices, reports, letters, brochures, documentation — rather than arbitrary web content.

**Status:** v0.1.0, Phase 1 complete + table-fragment continuity + compatibility scoring + render fingerprint expansion, with 121 passing tests.  
**License:** MIT OR Apache-2.0

## Phase Tracking

This section must be updated after every completed phase.

- **Current phase:** Grid layout landed; 131 passing tests
- **Latest completed phases:**
  - Phase 1: Honest table-fragment continuity with rowspan group analysis, legal break-point detection, reserved header/footer space, complex span matrix detection, truthful fallback
  - Phase 2: Per-document compatibility scoring with two-stage evaluation (provisional/final), weighted support levels, ranked risks, fixture-class taxonomy
  - Phase 3: Render fingerprint coverage expanded to all eligible fixtures with explicit exclusion policy and tighter test contract
  - Glyph-level font subsetting: selective glyph ID retention with remapping, composite glyph dependency resolution, rebuilt glyf/loca/hmtx/cmap/maxp tables
  - Controlled script execution: execution timeout, string concatenation in document.write, innerHTML extraction, ScriptExecutionResult tracking with skip reasons, surfaced in planning issues
  - Grid layout: fixed/fr/auto track sizing, row-major auto-placement, explicit grid-column/grid-row positioning, column/row spanning, gap support, grid-auto-flow
- **Next phase queue:**
  1. Per-fixture policy profiles for script and asset modes
  2. Controlled script runtime (Phase 3: DOM mutation checkpoints, fetch/timeout policy)
  3. Quality benchmarking against Chrome output for supported subset

---

## Tech Stack & Core Dependencies

| Category | Technology | Version |
|----------|-----------|---------|
| Language | Rust | Edition 2021 |
| Build system | Cargo (workspace) | resolver v2 |
| HTML parsing | `scraper` + `html5ever` | 0.26.0 |
| CSS parsing | `cssparser` | 0.36.0 |
| Tree structures | `ego-tree` | 0.11.0 |
| URL handling | `url` | 2.5.7 |
| HTTP client | `reqwest` (blocking, rustls-tls) | 0.12.24 |
| Image decoding | `image` (jpeg, png) | 0.25.8 |
| SVG rasterization | `resvg` (+ tiny-skia) | 0.45.1 |
| Font WOFF decoding | `flate2` | 1.1.9 |
| Font parsing | `ttf-parser` | 0.25.1 |
| Test utilities | `tempfile` | 3.23.0 |

PDF generation uses a **custom PDF backend** (not printpdf or similar) — implemented directly in `pdf.rs`.

---

## Architecture & Directory Structure

### Pipeline Architecture

The engine follows an 11-stage linear pipeline:

1. Input loading → 2. Asset resolution → 3. HTML parsing → 4. CSS parsing → 5. Script execution (deferred) → 6. Style computation → 7. Formatting tree → 8. Layout → 9. Pagination → 10. Paint list → 11. PDF emission

### Directory Tree

```
html-to-pdf/
├── Cargo.toml                    # Workspace root
├── Cargo.lock
├── .gitignore                    # target/, .DS_Store
├── README.md
├── RESEARCH_PLAN.md              # Strategic research & feasibility analysis
│
├── crates/
│   ├── html2pdf-core/            # Core rendering engine (all logic lives here)
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs            # Module exports
│   │       ├── engine.rs         # Engine struct — orchestrates the pipeline
│   │       ├── error.rs          # RenderError enum and Result type alias
│   │       ├── model.rs          # All data types (requests, documents, styles, layout)
│   │       ├── analysis.rs       # HTML/CSS feature detection and classification
│   │       ├── pipeline.rs       # Rendering plan construction and stage management
│   │       ├── resolver.rs       # Asset resolution, image/font/stylesheet loading
│   │       ├── style.rs          # CSS parsing, selector matching, style computation
│   │       ├── layout.rs         # Block/inline/flex/table layout engine (~3600 lines)
│   │       ├── pagination.rs     # Page fragmentation with keep-together logic and repeated table header/footer handling
│   │       ├── pdf.rs            # PDF generation, font embedding, paint operations
│   │       └── tests.rs          # Full test suite (~1600 lines)
│   │
│   ├── html2pdf/                 # Public library facade (re-exports core)
│   │   ├── Cargo.toml
│   │   └── src/lib.rs
│   │
│   └── html2pdf-cli/             # CLI tool
│       ├── Cargo.toml
│       └── src/main.rs           # inspect/prepare/layout/paginate/render commands
│
├── docs/
│   ├── ARCHITECTURE.md           # System design, pipeline stages, crate organization
│   ├── COMPATIBILITY.md          # Feature support matrix (Ready/Conditional/Blocked)
│   └── ROADMAP.md                # 5-phase development plan
│
└── fixtures/
    ├── corpus/
│   ├── manifest.json         # Test case definitions (6 cases)
│   ├── regression-snapshots.json # Inspect/paginate regression signatures
    │   ├── invoice-static.html   # Static invoice with tables, external CSS, remote image
    │   ├── article-svg.html      # Article with inline SVG, inline styles
    │   ├── flex-wrap.html        # Wrapped flex layout readiness fixture
    │   └── dashboard-scripted.html # Blocked case: canvas + script
    └── fonts/
        ├── demo.ttf              # Demo TrueType font
        ├── colr_1.ttf            # Color font for testing
        └── colr_1_LICENSE.txt
```

### Three-Crate Workspace

- **html2pdf-core**: All rendering logic — parsing, layout, pagination, PDF generation
- **html2pdf**: Thin facade that re-exports core types as stable public API
- **html2pdf-cli**: Command-line interface with debugging subcommands

---

## Key Components & Entry Points

### Engine (`engine.rs`)

Main `Engine` struct with sequential pipeline methods:

- `inspect(request)` → `RenderPlan` — Analyze HTML, detect features, determine execution mode
- `prepare(request)` → `PreparedDocument` — Resolve and load all assets (CSS, images, fonts)
- `layout(request)` → `LayoutDocument` — Compute block/inline/flex/table layout tree
- `paginate(request)` → `PaginatedDocument` — Fragment layout into pages
- `render(request)` → `Vec<u8>` — Full pipeline end-to-end, returns PDF bytes

### Core Data Models (`model.rs`)

- **RenderRequest**: Input HTML string + base URL + asset policy
- **ExecutionMode**: `Ready` | `Conditional` | `Blocked` — determines if rendering proceeds
- **FeatureKind**: 15+ feature types (SVG, WebFont, Grid, Canvas, Script, etc.)
- **LayoutViewport**: Page dimensions (default A4: 595×842 pt) and content margins
- **ComputedStyle**: 50+ CSS properties (display, position, colors, borders, flex, etc.)
- **LayoutNode**: Tree node with position, size, computed style, children
- **PaginatedDocument**: Vector of `PaginatedPage` with fragment boundaries
- **EngineConfig**: `allow_remote_assets`, `allow_scripts`, and `local_font_paths` controls

### Layout Engine (`layout.rs` — largest file, ~3600 lines)

- **Block layout**: Vertical stacking, margin collapsing, whitespace handling
- **Inline layout**: Text measurement, inline runs, word wrapping
- **Flex layout**: Row/column, wrap, flex-grow, flex-basis, row-axis flex-shrink, align-self, align-content, gap, justify-content, align-items
- **Table layout**: Cell placement, colspan/rowspan, column auto-sizing, collapsed row-edge border participation, `tfoot` ordering, repeated header/footer continuation spacing, and rowspan keep-together that respects reserved body space
- **Positioning**: static, relative offsets, fixed overlays, and scoped absolute inset anchoring
- **Positioning**: Fixed headers/footers repeated on all pages plus absolute out-of-flow child placement with inset anchoring
- **Page breaks**: `break-before`, `break-after`, `break-inside: avoid`

### PDF Generator (`pdf.rs`)

- Custom PDF object model (Catalog → Pages → Page → Content Stream)
- 12 base PDF fonts (Helvetica, Times, Courier × 4 weight/style variants)
- Embedded TrueType fonts with glyph width metrics, PDF character-range subsetting, non-essential sfnt table pruning, and glyph-level `glyf`/`loca` stream truncation
- Paint operations: Rect (backgrounds/borders), Text, Image
- RGB color model, coordinate system inversion for PDF

### Style System (`style.rs`)

- CSS selector matching via `cssparser`
- Cascade and inheritance
- @font-face parsing with `src()` and `format()` extraction
- @media rule support (including print media)

### Asset Resolver (`resolver.rs`)

- URL resolution (relative, absolute, HTTP/HTTPS, file://)
- Asset policy enforcement (LocalOnly vs AllowRemote)
- Image handling: SVG detection by content, rasterization via resvg, RGBA→RGB conversion
- Font handling: @font-face URL extraction, `local()` lookup across configured/system font roots, TrueType/WOFF preparation, scoped WOFF2 decompression via system tooling, WOFF normalization to sfnt, non-essential table pruning, metric extraction via ttf-parser

### CLI (`html2pdf-cli/src/main.rs`)

Five subcommands matching pipeline stages:
```
html2pdf-cli inspect <html> [base-url]    # Feature detection & planning
html2pdf-cli prepare <html> [base-url]    # Asset resolution report
html2pdf-cli layout <html> [base-url]     # Layout tree with positions
html2pdf-cli paginate <html> [base-url]   # Page fragment report
html2pdf-cli render <html> <out.pdf> [base-url]  # Generate PDF
```

---

## Coding Conventions & Patterns

### Style

- **Flat module structure** — no deep nesting, one file per concern
- **Concrete types over traits** — minimal trait abstraction, prefers structs
- **Result propagation** — custom `RenderError` enum, `Result<T>` alias throughout
- **Owned data** — models use `String` (not `&str`) for flexibility
- **Liberal cloning** — prioritizes correctness over allocation optimization at this stage
- **No unsafe code** in any crate
- **Descriptive naming** — `collect_paint_ops`, `fragment_node`, `resolve_asset_url`

### Testing (`tests.rs`)

- **Fixture-based** — uses `include_str!` on corpus HTML files
- **Pipeline-stage tests** — inspect, prepare, layout, paginate, render tested independently
- **Current count** — 110 passing tests in the full workspace run
- **Assertion patterns** — validates feature detection, asset counts, layout positions, page counts
- **tempfile** for temporary test directories
- Run with: `cargo test -p html2pdf-core`

### Error Types

```rust
enum RenderError {
    InvalidBaseUrl(String),
    AssetResolution(String),
    ResourceLoad(String),
    PlanningBlocked(String),
    RenderingUnavailable(String),
}
```

---

## Infrastructure & Deployment

### Build

Pure Cargo build system. No additional tooling.

```bash
cargo build                        # Build all crates
cargo build -p html2pdf-cli        # Build CLI only
cargo test                         # Run all tests
cargo test -p html2pdf-core        # Run core tests only
cargo run -p html2pdf-cli -- render input.html output.pdf
```

### Not Present (as of current state)

- No Docker / docker-compose
- No CI/CD pipelines (.github/workflows, etc.)
- No environment files (.env)
- No Makefile or build scripts
- No linting/formatting configs (clippy config, rustfmt.toml)
- No deployment configurations
- Not currently a Git repository

---

## Feature Support Matrix

| Feature | Status |
|---------|--------|
| Static HTML/CSS | Supported |
| External stylesheets | Supported |
| Remote images (JPEG, PNG) | Supported |
| Inline SVG | Supported (rasterized) |
| TrueType web fonts (@font-face) | Supported |
| WOFF web fonts (@font-face) | Supported |
| WOFF2 web fonts (@font-face) | Supported in scoped form via `woff2_decompress` |
| `local()` web fonts (@font-face) | Supported in scoped form |
| Print media queries | Supported |
| Block/inline layout | Supported |
| Flexbox (row/column) | Supported with wrap, wrapped-row `align-content`, `flex-basis`, row-axis `flex-shrink`, column-axis flex grow/shrink, `align-self`, cross-axis stretch, separate `row-gap`/`column-gap`, distributed `space-around`/`space-evenly` alignment, and absolute-positioned out-of-flow children |
| Tables (colspan/rowspan) | Supported |
| Fixed and absolute positioning | Supported in scoped form |
| Page breaks | Supported |
| Borders, backgrounds, colors | Supported |
| Grid layout | Not yet |
| JavaScript execution | Not yet (Phase 3) |
| Canvas / WebGL | Out of scope |
| Shadow DOM / Custom elements | Out of scope |

---

## Development Roadmap

- **Phase 0** (Complete): Scope definition, compatibility contract, test corpus, planning engine
- **Phase 1** (In Progress): HTML/CSS parsing, layout, pagination, basic PDF, images, SVG, fonts, tables, flex, static/relative/fixed/absolute positioning, box painting
- **Latest completed phase:** Rowspan keep-together that respects repeated header/footer body space
- **Next phase:** Glyph-level font-file subsetting beyond table pruning
- **Upcoming phases after that:** Controlled JavaScript execution and regression automation, broader positioning semantics when stacking can be modeled honestly, then broader table-fragment continuity

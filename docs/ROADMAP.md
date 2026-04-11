# Roadmap

## Phase 0

- establish scope and non-goals
- define compatibility levels
- create a seed corpus
- create a planning engine

## Phase 1

- add HTML parser integration
- add CSS parsing
- add asset resolution
- implement block and inline layout
- emit basic paged PDF output
- add basic raster image preparation and painting
- add inline SVG rasterization and painting
- add base PDF font selection from CSS family, weight, and style
- add prepare-time TrueType `@font-face` loading and PDF font embedding
- add prepare-time WOFF decoding and PDF embedding through normalized TrueType sfnt data
- add print page break controls for `break-before`, `break-after`, and `break-inside: avoid`
- add scoped table layout for rows, cells, and basic colspan handling
- add basic rowspan handling for scoped table layout
- extend rowspan cells to span the combined height of their covered rows
- add content-aware and explicit-width driven table column sizing
- add basic `border-collapse: collapse` resolution for tables
- keep connected rowspan row groups together on the next page when they fit
- continue visible rowspan cells across later page fragments when the span must break
- add scoped flex layout for row and column containers with gap and basic alignment
- add basic `flex-wrap: wrap` support for row flex containers
- add basic `flex-basis` sizing for row and column flex containers
- add basic row-axis `flex-shrink` support for flex overflow
- add `align-self` overrides and cross-axis stretch behavior for scoped flex layout
- add wrapped-row `align-content` distribution for explicit-height flex containers
- add separate `row-gap` and `column-gap` behavior for scoped flex layout
- add column-axis flex grow and shrink sizing behavior
- add distributed `space-around` and `space-evenly` alignment for flex item and wrapped-line spacing
- add scoped fixed positioning for repeated page headers and footers
- add scoped absolute positioning with inset anchoring inside block and flex containers
- add scoped relative positioning offsets without reflowing later siblings
- add keep-together pagination for atomic blocks and simple flow containers that fit on the next page
- omit empty continuation fragments when only container padding overlaps a page
- repeat `thead` rows on continuation pages for paginated tables
- reserve continuation-page space for repeated `thead` rows so later rows paginate cleanly
- place `tfoot` rows after body rows in scoped table layout
- repeat `tfoot` rows on continuation pages with reserved footer space
- include row-edge borders in collapsed table border conflict resolution
- account for repeated header/footer body space when deciding whether a connected rowspan group can stay together on the next page
- add basic box painting for backgrounds, borders, and text color in PDF output

## Phase 2

- ~~deepen embedded-font optimization with glyph-level subsetting~~ (done)
- ~~add controlled script execution with explicit limits~~ (done: execution timeout, string concatenation, innerHTML extraction, result tracking)
- only then extend positioning beyond current static, relative, fixed, and absolute support

## Phase 3

- add controlled script execution
- expose execution limits
- add DOM mutation checkpoints

## Phase 4

- add caching and glyph-level font-file subsetting
- add regression automation
- add image diff and pagination diff tooling

# HTML to PDF Without a Headless Browser

## Goal

Build an HTML-to-PDF library that does not launch a headless browser but can render input HTML with CSS, JavaScript, remote assets, fonts, SVG, and common web patterns.

## Core finding

Exact PDF output for arbitrary modern HTML is not realistically achievable without a browser-class rendering engine.

If the target is:

- arbitrary HTML from the web
- modern CSS
- JavaScript-driven DOM changes
- CDN assets
- fonts
- SVG
- canvas or chart libraries
- browser-like layout fidelity

then the project is no longer a normal PDF library. It becomes an embedded browser engine plus a PDF backend.

## Why this is hard

Rendering modern HTML requires all of the following:

- HTML parsing
- DOM construction and mutation
- CSS parsing
- selector matching
- cascade and inheritance
- style computation
- formatting contexts and layout
- pagination
- painting and compositing
- font discovery, shaping, and fallback
- image fetching and decoding
- SVG rendering
- JavaScript execution
- networking, caching, and security controls
- PDF generation

Even if JavaScript is embedded with something like QuickJS, that only solves script execution. It does not solve layout, painting, or browser APIs.

## What current engines show

### Browser-based

- Puppeteer uses Chrome or Firefox and prints the page with print CSS support.
- wkhtmltopdf uses Qt WebKit and is explicitly based on an old web engine.

### Browserless print engines

- Prince is strong for print CSS and supports JavaScript, but its JavaScript support is limited to mostly ES5 and partial ES6.
- Antenna House Formatter is strong for paged output, but its own docs warn that many web-designed HTML documents need adjustment.
- WeasyPrint is explicitly not based on WebKit or Gecko and supports print-focused HTML and CSS, not full browser behavior.

### Browser-assisted paged layout tools

- Vivliostyle and Paged.js paginate HTML in a browser context.
- These are good publishing tools, but they do not prove arbitrary browserless fidelity.

## Practical conclusion

There are only three viable product directions:

### Option 1

Build an exact renderer by embedding a real browser engine instead of launching a headless browser process.

This is the only path that can approach exactness for arbitrary HTML.

Tradeoff:

- huge engineering scope
- browser engine maintenance burden
- still effectively browser technology
- difficult packaging across platforms

### Option 2

Build a browserless print engine for a strict and documented subset of HTML and CSS.

This is the only realistic path for a new independent library.

Tradeoff:

- not exact for arbitrary websites
- not compatible with all JavaScript libraries
- must clearly define supported and unsupported features

### Option 3

Use a hybrid pipeline:

- browserless engine for print-first documents
- optional pre-render stage for dynamic pages

Tradeoff:

- no longer pure browserless for all inputs
- operational complexity increases

## Recommended direction

Do not target "all kinds of HTML" in v1.

Target this instead:

- static HTML documents
- external CSS
- web fonts
- images
- SVG
- print CSS
- paged media
- simple DOM-mutating JavaScript

Explicitly exclude in early versions:

- arbitrary client-side apps
- canvas and WebGL
- Shadow DOM fidelity
- complex browser APIs
- complex interactive widgets
- full framework hydration
- pixel-exact parity with Chrome

## Suggested architecture

Language recommendation: Rust

Reasons:

- strong performance and memory safety
- good ecosystem for parsers and rendering pieces
- good portability for library distribution

Suggested major components:

- HTML parser: html5ever
- CSS parser and transforms: Lightning CSS or Servo cssparser based stack
- style engine: Stylo-inspired or a simpler in-house style system
- JavaScript engine: QuickJS
- text shaping: HarfBuzz
- SVG renderer: resvg
- PDF backend: custom display-list-to-PDF backend, or an existing PDF writer

High-level pipeline:

1. Load input HTML and base URL
2. Fetch and resolve CSS, fonts, images, and other assets
3. Parse HTML into DOM
4. Parse CSS into CSSOM
5. Execute a limited document lifecycle for JavaScript
6. Compute styles
7. Build formatting tree
8. Run layout
9. Fragment into pages
10. Produce a display list
11. Emit PDF

## Recommended implementation phases

### Phase 0

Define scope, non-goals, and compatibility contract.

Deliverables:

- supported HTML/CSS matrix
- unsupported features list
- rendering test corpus
- quality benchmark against Chrome PDF for scoped documents

### Phase 1

Build a print-first MVP for static documents.

Support:

- HTML parsing
- local and remote CSS
- block and inline layout
- margins, padding, borders, backgrounds
- font loading
- text shaping
- images
- SVG
- page breaks
- headers, footers, page counters
- PDF output

Do not support yet:

- JavaScript
- flexbox
- grid
- tables with advanced edge cases
- forms
- canvas

### Phase 2

Add modern layout support.

Support:

- flexbox
- tables
- more positioning modes
- overflow handling
- transforms where feasible
- richer print CSS

### Phase 3

Add controlled JavaScript execution.

Support:

- script loading
- DOM mutation before layout
- timers with strict limits
- resource fetch policy
- sandboxing

Constraint:

- no claim of full browser API support

### Phase 4

Add production hardening.

Support:

- deterministic rendering
- font subsetting
- cache layers
- timeout controls
- resource quotas
- security model
- snapshot tests
- corpus-based regression suite

### Phase 5

Evaluate whether to stay subset-based or pivot to engine embedding.

Decision criteria:

- percentage of real-world pages that fail
- number of browser APIs users demand
- maintenance cost of closing compatibility gaps

## Product positioning

The strongest honest positioning is:

"A browserless HTML-to-PDF engine for print-first HTML documents."

The weakest positioning is:

"Works with all HTML exactly like Chrome, without using a browser."

That claim is not technically defensible unless the project embeds a real browser engine.

## Proposed first milestone

Build a minimal browserless engine that handles:

- invoices
- reports
- letters
- brochures
- documentation pages
- article-style layouts

Success criteria:

- same pagination on a fixed regression corpus
- embedded fonts
- remote asset loading
- SVG support
- acceptable fidelity against Chrome print output for scoped templates
- one callable API and one CLI

## Research sources

- WHATWG HTML Rendering: https://html.spec.whatwg.org/multipage/rendering.html
- W3C CSS Paged Media Level 3: https://www.w3.org/TR/css-page-3/
- Puppeteer: https://pptr.dev/
- Puppeteer PDF API: https://pptr.dev/next/api/puppeteer.page.pdf
- Prince intro: https://www.princexml.com/doc/intro-userguide/
- Prince JavaScript support: https://www.princexml.com/doc/15/js-support/
- WeasyPrint docs: https://doc.courtbouillon.org/weasyprint/
- Vivliostyle docs: https://docs.vivliostyle.org/en/
- Paged.js: https://pagedjs.org/en/about/
- jsdom: https://github.com/jsdom/jsdom
- wkhtmltopdf: https://wkhtmltopdf.org/
- wkhtmltopdf status: https://wkhtmltopdf.org/status
- Servo: https://github.com/servo/servo
- Stylo: https://github.com/servo/stylo
- html5ever: https://github.com/servo/html5ever
- Lightning CSS: https://github.com/parcel-bundler/lightningcss
- QuickJS: https://bellard.org/quickjs/
- resvg: https://github.com/linebender/resvg
- HarfBuzz: https://github.com/harfbuzz/harfbuzz

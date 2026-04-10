# Compatibility Contract

## Supported target in early development

- static HTML documents
- inline and external CSS
- local and remote assets when policy allows
- web fonts
- SVG
- print CSS
- paged media primitives

## Deferred

- JavaScript execution
- advanced tables
- flex layout
- grid layout
- transforms with browser-level fidelity
- forms and interactive widgets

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

The input uses features that are planned but not yet implemented.

### Blocked

The input uses features outside the project scope or beyond the current execution policy.

## Current feature classification

| Feature | Current classification |
| --- | --- |
| External CSS | Ready |
| Remote images | Ready with policy gate |
| Web fonts | Ready with policy gate |
| SVG | Ready |
| `@media print` | Ready |
| Tables | Conditional |
| Flexbox | Conditional |
| Grid | Blocked |
| Inline script | Blocked |
| External script | Blocked |
| Canvas | Blocked |
| Shadow DOM | Blocked |
| Custom elements | Blocked |

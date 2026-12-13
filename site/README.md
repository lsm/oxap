# OXAP documentation site

This first slice adds the publication pipeline and six navigation sections. It
keeps source documents in their original directories. Build-time staging copies
selected prose into `.content/source/`, links unstaged material to GitHub, adds
open-conflict notices, and generates schema pages and manifest inventory counts. Numeric schema tokens retain their original precision, including
the full uint64 boundary.
The final export step gives LLM Markdown links the repository base prefix,
including links between exported pages. Generated files are ignored. The conflict register preserves the audit IDs and
both claims; this site does not choose a winning side.

```sh
npm --prefix site ci
npm --prefix site run build
npm --prefix site run check
npm --prefix site run preview -- --port 4173
```

Visit `http://127.0.0.1:4173/oxap/`. Node 22 is used in CI.
`npm --prefix site run dev` stages the content and serves it with hot reload.

The home page is a custom theme under `.vitepress/theme/`. Its hero plays a
scripted run in the 0.2 wire format: `theme/home/sim.js` is the script, and
every branch a visitor can take through it is a trace the validator accepts.
`home.json` names the backends and the invalid fixtures the page shows;
staging resolves them against the harness catalog, the fixture manifest and
the validator rule register, and fails the build when one is missing. Every
count on the page is computed there too. The typeface is Recursive, bundled
from `@fontsource-variable/recursive`, so the page loads nothing from another
host.
Browser verification is documented in the repository's docs-site verify journey.

A repository administrator must select GitHub Actions as the Pages source and
allow the github-pages deployment environment. The workflow builds on PRs and
main; only main pushes or a main workflow dispatch deploy. It does not configure
Pages, a domain, or DNS. The first hosted smoke check remains pending until the
administrator enables deployment. Local preview checks cover the same base path.

The lockfile pins VitePress 1.6.4 and the LLM plugin. Compatible Vite and
minimatch overrides patch transitive advisories; Mermaid is pinned separately
for rendering the existing source diagrams. Dependency changes must rerun the
artifact and browser checks. Some development-tool advisories remain in this
stable VitePress line; preview binds only to loopback and Pages publishes static
output.

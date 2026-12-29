# Svodka landing page
Static, public product site for this repository. Russian at `/svodka/`; English at `/svodka/en/`. No runtime dependencies, tracking, cookies, external embeds, or remote fonts. The theme preference is stored in this origin's local storage.

## Preview
From the repository root run `python3 -m http.server 8000 --bind 127.0.0.1 --directory website`, then open `http://localhost:8000/`. Both entry points also work when opened as local HTML files. Pages use relative asset paths and keep visits on the requested locale. Without JavaScript, the system theme applies and all screenshots, downloads, and content remain accessible.

## Edit and check
- Edit both languages in `tools/render.py`; shared presentation is `assets/site.css`. Run `python3 website/tools/render.py` and commit both rendered HTML files along with edited sources.
- Run `python3 website/tools/check.py` (Python standard library). It validates languages, local assets, destination anchors and installed-platform links.
- Installer URLs are explicitly versioned. When updating them, check the tag and platform asset names and sizes against the real public Release. Update the version labels, notes, image provenance and preview disclaimers together. Do not substitute unsigned CI artifacts for Releases. The optional GitHub API is not called by visitors.
- Screenshots: `search` is the project’s existing v1.1.0 demonstration from `docs/images`. `record` and `report` are explicitly marked previews captured from the current development UI with synthetic meeting fixtures, not screenshots of the downloadable release. Hero graphic is original vector artwork paired with the demonstration quote; there is no recorded audio or playback. English examples translate the quote, not the current Russian speech recognizer. Social previews are 1200×630 PNGs rendered from the site.

## Deploy when approved
In this same repository, set **Settings → Pages → Source: GitHub Actions**. The Pages workflow builds only on `main` when `website/**` or its own workflow changes (or by explicit manual dispatch on `main`). It copies only HTML, locale pages and public assets into the artifact. It neither tags/releases nor changes the desktop project or its workflows. Use the resulting Actions deployment URL to confirm the public site. Direct platform downloads live on GitHub Releases, not on Pages.

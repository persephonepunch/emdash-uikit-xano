"""Builds seed/seed.json: the block types (ui_*), one pages collection, a menu,
and a demo home page that renders with no Xano or Brand Studio configured.
Run: python3 seed/build-seed.py"""
import json, re
from pathlib import Path

HERE = Path(__file__).parent
SRC = HERE / "block-types.json"  # the block type definitions, edited by hand
types = json.loads(SRC.read_text())
_n = 0
def k(p):
    global _n; _n += 1; return f"{p}-{_n}"
def pt(*paras):
    return [{"_type": "block", "_key": k("b"), "style": "normal", "markDefs": [],
             "children": [{"_type": "span", "_key": k("s"), "text": t, "marks": []}]} for t in paras]
def b(t, **f):
    return {"_type": t, "_version": 1, "_key": k(t), **f}

home = [
    b("ui_hero", heading="UIkit blocks on EmDash", subheading="Look from tokens, data from Xano",
      text="Every block is plain UIkit markup. The brand comes from CRM Sync's Brand Studio at request time, so a theme change needs no build.",
      button_label="See the components", button_link="/design/", height="Medium", align="Center"),
    b("ui_text", heading="How this site is put together", width="Medium", align="Left", background="Default", spacing="Normal",
      body=pt("Pages are made of blocks you add, reorder and edit in the admin. Each block renders UIkit classes (uk-section, uk-grid, uk-card) inside a .crm-brand wrapper.",
              "Set BRAND_SLUG to style the blocks from a Brand Studio brand. Set XANO_BASE_URL or XANO_PROXY_URL to turn on the Xano list and form blocks. Leave them empty and those parts simply don't render.")),
    b("ui_tiles", heading="Start here", background="Muted", spacing="Normal", tiles=[
        {"title": "Brand configurator", "button_label": "Open", "button_link": "/design/", "color": "Primary"},
        {"title": "Edit pages", "button_label": "Admin", "button_link": "/_emdash/admin", "color": "Dark"},
        {"title": "Read the runbook", "button_label": "Design System runbook", "button_link": "https://files.ysl150.com/runbooks/design-system/", "color": "Light"}]),
    b("ui_banner", heading="Add a Xano list or form", background="Dark", spacing="Normal",
      body=pt("In the admin, add a Xano list block with a GET endpoint (group/path), or a Xano form block with a POST endpoint and its fields. Blocks without an endpoint stay hidden."),
      button_label="EmDash admin", button_link="/_emdash/admin"),
]
seed = {
    "$schema": "https://emdashcms.com/seed.schema.json", "version": "1",
    "meta": {"name": "UIkit blocks with Xano", "description": "UIkit BEM blocks themed from Brand Studio, with Xano list and form blocks", "author": "YSL150 LLC"},
    "settings": {"title": "UIkit Blocks", "tagline": "EmDash · UIkit · Xano", "seo": {"titleSeparator": "—"}},
    "blockTypes": types,
    "collections": [{"slug": "pages", "label": "Pages", "labelSingular": "Page", "urlPattern": "/{slug}",
                     "supports": ["drafts", "revisions", "preview"],
                     "fields": [{"slug": "title", "label": "Title", "type": "string", "required": True},
                                {"slug": "content", "label": "Sections", "type": "blocks",
                                 "validation": {"allowedTypes": [t["slug"] for t in types]}}]}],
    "menus": [{"name": "primary", "label": "Primary Navigation", "items": [
        {"type": "custom", "label": "Home", "url": "/"},
        {"type": "custom", "label": "Design", "url": "/design/"}]}],
    "content": {"pages": [{"id": "home", "slug": "home", "status": "published", "data": {"title": "Home", "content": home}}]},
}
(HERE / "seed.json").write_text(json.dumps(seed, indent="\t", ensure_ascii=False) + "\n")
print("seed.json:", len(types), "block types,", len(home), "home blocks")

This is an EmDash site (Astro, server-rendered, on Cloudflare Workers). See README.md for what each file does.

- Admin: http://localhost:4321/_emdash/admin. EmDash docs as an MCP server: https://docs.emdashcms.com/mcp
- Block types live in `seed/block-types.json`; run `python3 seed/build-seed.py` to rebuild `seed/seed.json`.
- Adding a block: define it in `block-types.json`, add the component under `src/components/blocks/`, and map it in `BLOCKS` and `NEEDS` in `src/components/BlockPage.astro`.
- Blocks use UIkit classes only (`uk-*`), with BEM-style `crm-*` names for anything custom. No bare element selectors in block styles: they would leak out of `.crm-brand`.
- Brand colours, type and radius come from Brand Studio via `/brand.css`. Don't hard-code brand values in blocks.
- Never commit `.dev.vars`, Xano secrets or Turnstile secret keys.

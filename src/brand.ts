// The CRM Sync Brand Studio brand this site is styled from, set as BRAND_SLUG in
// wrangler.jsonc "vars". Read by src/brand-css.ts (the /brand.css proxy), the
// admin Customize page and /design/. Empty: no brand CSS; blocks use plain UIkit.
import { env } from "cloudflare:workers";

export const BRAND_SLUG = ((env as { BRAND_SLUG?: string }).BRAND_SLUG || "").trim();
export const BRAND_STUDIO = "https://crm-sync.dev";

// /brand.css: the brand theme from CRM Sync's Brand Studio, with every rule
// limited to `.crm-brand`, the wrapper around each page block. Brand Studio's
// theme.css restyles all `uk-*` classes; scoped, it reaches only the blocks and
// leaves anything else on the page (an embed, older sections) alone. No build
// step: publishing in Brand Studio restyles the site within five minutes.
import { BRAND_SLUG, BRAND_STUDIO } from "./brand";

const SOURCE = BRAND_SLUG ? `${BRAND_STUDIO}/brand/${encodeURIComponent(BRAND_SLUG)}/theme.css` : "";
const SCOPE = ".crm-brand";

// Corrections on top of Brand Studio's theme, inside the blocks only:
// - some themes give labels, the danger button, and a focused primary
//   button text in the same color as their background (the hover COLOR itself
//   is Brand Studio's: Hover state, or More variables > Primary button hover);
// - Brand Studio's theme.css sets the plain .uk-alert background after
//   .uk-alert-primary, so a primary alert came out grey.
const FIXES = `
${SCOPE} .uk-label,${SCOPE} .uk-button-danger{color:#fff}
${SCOPE} .uk-button-primary:focus,${SCOPE} .uk-button-primary:hover{color:#fff}
${SCOPE} .uk-alert-primary{background:var(--global-primary-background,var(--brand-primary));color:#fff}
`;

function scopeSelectors(selectors: string) {
	return selectors
		.split(",")
		.map((s) => s.trim())
		.filter(Boolean)
		.map((s) => (s === ":root" || s === "html" || s === "body" ? SCOPE : `${SCOPE} ${s}`))
		.join(",");
}

// Prefixes the selectors of each rule, descending into @media and @supports.
export function scopeCss(css: string): string {
	let out = "";
	let i = 0;
	css = css.replace(/\/\*[\s\S]*?\*\//g, "");
	while (i < css.length) {
		const open = css.indexOf("{", i);
		if (open === -1) break;
		const head = css.slice(i, open).trim();
		let depth = 1;
		let j = open + 1;
		while (j < css.length && depth) {
			if (css[j] === "{") depth++;
			else if (css[j] === "}") depth--;
			j++;
		}
		const body = css.slice(open + 1, j - 1);
		if (/^@(media|supports|container)/.test(head)) out += `${head}{${scopeCss(body)}}\n`;
		else if (head.startsWith("@")) out += `${head}{${body}}\n`;
		else out += `${scopeSelectors(head)}{${body}}\n`;
		i = j;
	}
	return out;
}

const CACHE_KEY = `https://brand-css.internal/${BRAND_SLUG || "none"}.css`;

async function build(fresh: boolean): Promise<string> {
	if (!SOURCE) return "";
	try {
		const res = await fetch(SOURCE, { cf: { cacheTtl: fresh ? 0 : 300 } });
		if (!res.ok) return "";
		// Brand fonts are served by Brand Studio, so their relative URLs point there.
		const text = (await res.text()).replace(/url\("\/brand\//g, `url("${BRAND_STUDIO}/brand/`);
		return `/* ${SOURCE}, scoped to ${SCOPE} */\n${scopeCss(text)}${FIXES}`;
	} catch {
		// Brand Studio unreachable: the blocks fall back to the site's UIkit theme.
		return "";
	}
}

function cssResponse(css: string) {
	return new Response(css, {
		headers: {
			"Content-Type": "text/css; charset=utf-8",
			"Cache-Control": `public, max-age=${css ? 300 : 30}`,
		},
	});
}

export async function brandCss(ctx: ExecutionContext): Promise<Response> {
	const hit = await caches.default.match(CACHE_KEY);
	if (hit) return hit;
	const css = await build(false);
	const response = cssResponse(css);
	if (css) ctx.waitUntil(caches.default.put(CACHE_KEY, response.clone()));
	return response;
}

/**
 * Re-reads the theme from Brand Studio, skipping both caches, after a save in
 * the admin's Brand page. Returns the number of scoped rules, or 0 on failure.
 * The edge cache is per data center, so other locations catch up within 5 minutes.
 */
export async function refreshBrandCss(): Promise<number> {
	const css = await build(true);
	if (!css) return 0;
	await caches.default.put(CACHE_KEY, cssResponse(css));
	return css.split("\n").length - 2;
}

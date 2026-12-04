// Calls Xano in one of two ways, set in wrangler.jsonc "vars" (or .dev.vars):
//
//   XANO_BASE_URL   Direct: "https://<your-instance>.xano.io". An endpoint "group/path"
//                   becomes https://<your-instance>.xano.io/api:group/path.
//   XANO_PROXY_URL  Through your own forwarding service (a Worker or container that
//                   allowlists endpoints and verifies Turnstile). "group/path" becomes
//                   <proxy>/xano/group/path. If a service binding named XANO is set,
//                   server-side calls use it instead of the public URL.
//
// With neither set, Xano blocks render nothing: fail toward less.
import { env } from "cloudflare:workers";

const vars = env as { XANO?: Fetcher; XANO_PROXY_URL?: string; XANO_BASE_URL?: string };
export const XANO_PROXY = (vars.XANO_PROXY_URL || "").replace(/\/+$/, "");
export const XANO_BASE = (vars.XANO_BASE_URL || "").replace(/\/+$/, "");

/** "api:abc123/news" or "/abc123/news/" -> "abc123/news" */
export function xanoEndpoint(endpoint: string) {
	return endpoint.trim().replace(/^\/+/, "").replace(/^api:/, "").replace(/\/+$/, "");
}

/** The browser-facing URL for an endpoint, or "" when Xano isn't configured. */
export function xanoUrl(endpoint: string) {
	const ep = xanoEndpoint(endpoint);
	if (!ep) return "";
	if (XANO_PROXY) return `${XANO_PROXY}/xano/${ep}`;
	if (XANO_BASE) return `${XANO_BASE}/api:${ep}`;
	return "";
}

/** Calls the proxy on the server, over the XANO service binding when deployed. */
export function xanoServiceFetch(path: string): Promise<Response> {
	if (!XANO_PROXY) return Promise.reject(new Error("XANO_PROXY_URL is not set"));
	const request = new Request(`${XANO_PROXY}${path}`, { headers: { accept: "application/json" } });
	// `astro dev` has no proxy Worker for the binding to reach.
	const useBinding = vars.XANO && !import.meta.env.DEV;
	return useBinding ? vars.XANO!.fetch(request) : fetch(request);
}

/** GET from Xano on the server. */
export async function xanoGet(endpoint: string): Promise<unknown> {
	const url = xanoUrl(endpoint);
	if (!url) throw new Error("Xano is not configured (set XANO_BASE_URL or XANO_PROXY_URL)");
	const response = XANO_PROXY
		? await xanoServiceFetch(`/xano/${xanoEndpoint(endpoint)}`)
		: await fetch(url, { headers: { accept: "application/json" } });
	if (!response.ok) throw new Error(`Xano ${xanoEndpoint(endpoint)}: HTTP ${response.status}`);
	return response.json();
}

/** Xano list endpoints return an array, or a page of results with `items`. */
export function xanoItems(data: unknown): Record<string, unknown>[] {
	const list = Array.isArray(data) ? data : (data as { items?: unknown })?.items;
	return Array.isArray(list) ? list.filter((x) => x && typeof x === "object") : [];
}

/** Reads "title" or a dotted path like "image.url" from a record. */
export function pick(record: Record<string, unknown>, path?: string | null): unknown {
	if (!path) return undefined;
	return path.split(".").reduce<unknown>((value, key) => (value as Record<string, unknown> | undefined)?.[key], record);
}

/**
 * A link from a Xano record, or undefined if it isn't safe to put in href:
 * only http(s), mailto and same-site paths ("/about", not "//host"). Anything
 * else, such as javascript: or data:, would run or load for every visitor,
 * and a cached page serves it to all of them.
 */
export function safeHref(value: unknown): string | undefined {
	if (typeof value !== "string") return undefined;
	const v = value.trim();
	// Browsers drop tabs and newlines in URLs, so "/\t/evil.example" would become "//evil.example".
	if (/[\u0000-\u001f\u007f]/.test(v)) return undefined;
	if (/^\/(?![\/\\])/.test(v)) return v;
	try {
		const url = new URL(v);
		return ["http:", "https:", "mailto:"].includes(url.protocol) ? url.href : undefined;
	} catch {
		return undefined;
	}
}

/** A Xano image field is an object with a url (or a path on the instance); plain URLs pass through. */
export function imageUrl(value: unknown): string | undefined {
	if (typeof value === "string") return /^https?:\/\//.test(value) ? value : undefined;
	const v = value as { url?: string } | undefined;
	return typeof v?.url === "string" ? v.url : undefined;
}

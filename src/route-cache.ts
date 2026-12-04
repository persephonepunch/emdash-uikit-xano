// Route caching: Astro's route cache, stored in Cloudflare's Workers cache
// (astro.config.mjs sets the provider). Pages are rendered once and served from
// the edge until a tag purge or maxAge, like ISR.
//
// What a cached page holds goes to every visitor, so the data on it is loaded
// before anything renders, and a page whose data didn't load is not cached.
import { xanoEndpoint, xanoGet, xanoItems } from "./xano";

/** Pages with only EmDash content. EmDash purges them on publish, so this is a ceiling. */
export const PAGE_MAX_AGE = 60 * 60 * 24;
/** Pages showing Xano data. Nothing purges them when Xano changes, so they expire soon. */
export const XANO_MAX_AGE = 60;

export type XanoLoad = { items: Record<string, unknown>[] } | { failed: true };

type Section = { _type?: string; _key?: string; endpoint?: string | null };

/**
 * Loads every Xano list on the page, keyed by the section's `_key`, before the
 * page renders. A failure is logged (Workers Logs) and never written into the
 * HTML, which would show the endpoint and error to every visitor once cached.
 */
export async function loadXanoLists(content: unknown): Promise<Map<string, XanoLoad>> {
	const sections = (Array.isArray(content) ? content : []) as Section[];
	const lists = sections.filter((s) => s?._type === "ui_xano_list" && s._key && s.endpoint);
	const loads = await Promise.all(
		lists.map(async (s): Promise<[string, XanoLoad]> => {
			try {
				return [s._key!, { items: xanoItems(await xanoGet(s.endpoint!)) }];
			} catch (e) {
				console.error(`[xano-list] ${xanoEndpoint(s.endpoint!)}: ${e instanceof Error ? e.message : String(e)}`);
				return [s._key!, { failed: true }];
			}
		}),
	);
	return new Map(loads);
}

/**
 * The page's cache options, or `false` when the page must not be cached.
 * Xano lists add an `xano:<group/path>` tag, so a signed Xano webhook can
 * purge the pages that show an endpoint.
 */
export function pageCacheOptions(
	hint: { tags?: string[]; lastModified?: Date } | undefined,
	xano: Map<string, XanoLoad>,
	content: unknown,
) {
	const loads = [...xano.values()];
	if (loads.some((l) => "failed" in l)) return false as const;
	const endpoints = ((Array.isArray(content) ? content : []) as Section[])
		.filter((s) => s?._type === "ui_xano_list" && s._key && xano.has(s._key))
		.map((s) => `xano:${xanoEndpoint(s.endpoint!)}`);
	return {
		...hint,
		maxAge: endpoints.length ? XANO_MAX_AGE : PAGE_MAX_AGE,
		tags: [...(hint?.tags ?? []), ...(endpoints.length ? ["xano", ...new Set(endpoints)] : [])],
	};
}

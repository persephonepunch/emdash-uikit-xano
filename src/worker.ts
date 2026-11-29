import handler, { createScheduledHandler, PluginBridge } from "@emdash-cms/cloudflare/worker";
import { brandCss, refreshBrandCss } from "./brand-css";

export { PluginBridge };

// Set NOINDEX = "true" in wrangler.jsonc "vars" for a preview or demo copy that
// must stay out of search results.

export default {
	...handler,
	async fetch(request, env, ctx) {
		const url = new URL(request.url);
		let response: Response;
		if (url.pathname === "/brand.css") {
			// ?refresh=1 (sent by /design/ after a Brand Studio save) skips the 5-minute cache.
			if (url.searchParams.has("refresh")) await refreshBrandCss();
			response = await brandCss(ctx);
		} else {
			response = await handler.fetch!(request, env, ctx);
		}
		if ((env as { NOINDEX?: string }).NOINDEX !== "true") return response;
		const headers = new Headers(response.headers);
		headers.set("X-Robots-Tag", "noindex, nofollow");
		return new Response(response.body, {
			status: response.status,
			statusText: response.statusText,
			headers,
		});
	},
	scheduled: createScheduledHandler(),
} satisfies ExportedHandler;

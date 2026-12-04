// Last line of defence for the route cache (src/route-cache.ts): a response tied
// to one person is never stored in the shared edge cache, whatever the page asked
// for. EmDash already opts out editor and preview renders; this covers the rest:
// a request that carries credentials, or a response that sets a cookie.
import { defineMiddleware } from "astro:middleware";

export const onRequest = defineMiddleware(async (context, next) => {
	const response = await next();
	if (!context.cache?.enabled) return response;
	const reason = context.request.headers.has("authorization")
		? "Authorization header"
		: response.headers.has("set-cookie") || !context.cookies.headers().next().done
			? "Set-Cookie"
			: "";
	if (reason) {
		context.cache.set(false);
		console.warn(`[route-cache] not cached (${reason}): ${new URL(context.request.url).pathname}`);
	}
	return response;
});

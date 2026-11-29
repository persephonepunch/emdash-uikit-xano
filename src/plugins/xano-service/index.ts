// Runtime half of the xano-service plugin (descriptor.ts is the build-time half):
// shows whether the Xano forwarding service (XANO_PROXY_URL) is
// up, when its container last started, and which Xano endpoints it forwards.
// Read-only; the endpoint list is changed in the service's repo (XANO_ROUTES in
// its wrangler.jsonc).
import { definePlugin } from "emdash";
import { XANO_PROXY, xanoServiceFetch } from "../../xano";

// Plain values, not descriptor.ts: its paths come from `new URL(..., import.meta.url)`,
// which works in astro.config.mjs but throws "Invalid URL string" in the deployed
// Worker, where import.meta.url is not a file URL. That took every route down.
const ADMIN = "xano-service/admin";
const PAGES = [{ path: "/status", label: "Xano service", icon: "plug" }];

export function createPlugin() {
	return definePlugin({
		id: "xano-service",
		version: "1.0.0",
		admin: { entry: ADMIN, pages: PAGES },
		routes: {
			status: {
				handler: async () => {
					const started = Date.now();
					try {
						const response = await xanoServiceFetch("/health");
						const latency = Date.now() - started;
						const body = await response.text();
						let health: unknown = null;
						try {
							health = JSON.parse(body);
						} catch {
							// Not JSON: the Worker answered but the container did not start.
						}
						return {
							url: XANO_PROXY,
							reachable: response.ok,
							status: response.status,
							latency_ms: latency,
							health,
							error: response.ok ? null : body.slice(0, 300),
							checked_at: new Date().toISOString(),
						};
					} catch (e) {
						return {
							url: XANO_PROXY,
							reachable: false,
							status: 0,
							latency_ms: Date.now() - started,
							health: null,
							error: e instanceof Error ? e.message : String(e),
							checked_at: new Date().toISOString(),
						};
					}
				},
			},
		},
	});
}

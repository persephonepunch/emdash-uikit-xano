// Build-time half of the xano-service plugin, imported by astro.config.mjs.
// Runs only in Node: index.ts (the Worker runtime half) must not import it.
import type { PluginDescriptor } from "emdash";

export const ENTRY = new URL("./index.ts", import.meta.url).pathname;
export const ADMIN = new URL("./admin.tsx", import.meta.url).pathname;
export const PAGES = [{ path: "/status", label: "Xano service", icon: "plug" }];

export function xanoService(): PluginDescriptor {
	return { id: "xano-service", version: "1.0.0", entrypoint: ENTRY, adminEntry: ADMIN, adminPages: PAGES };
}

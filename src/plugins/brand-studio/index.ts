// Runtime half of the brand-studio plugin (descriptor.ts is the build-time half): adds the
// admin "Customize" page, which opens CRM Sync's Brand Studio for this site's brand. The
// site's block styles come from that brand's theme.css (src/brand-css.ts), so publishing
// there restyles the site. One route, config, tells the admin page which brand to open.
import { definePlugin } from "emdash";
import { BRAND_SLUG } from "../../brand";

// Plain values, not descriptor.ts: its paths come from `new URL(..., import.meta.url)`,
// which throws in the deployed Worker (see the xano-service plugin).
const ADMIN = "brand-studio/admin";
const PAGES = [{ path: "/customize", label: "Customize", icon: "palette" }];

export function createPlugin() {
	return definePlugin({
		id: "brand-studio",
		version: "1.0.0",
		admin: { entry: ADMIN, pages: PAGES },
		routes: {
			config: { handler: async () => ({ slug: BRAND_SLUG }) },
		},
	});
}

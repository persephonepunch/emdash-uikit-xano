import cloudflare from "@astrojs/cloudflare";
import react from "@astrojs/react";
import { d1, r2 } from "@emdash-cms/cloudflare";
import { defineConfig } from "astro/config";
import emdash from "emdash/astro";
import { xanoService } from "./src/plugins/xano-service/descriptor.ts";
import { brandStudio } from "./src/plugins/brand-studio/descriptor.ts";

export default defineConfig({
	output: "server",
	adapter: cloudflare(),
	image: {
		layout: "constrained",
		responsiveStyles: true,
	},
	integrations: [
		// React is for the EmDash admin and the two plugin admin pages only; the site ships none.
		react(),
		emdash({
			database: d1({ binding: "DB", session: "auto", coalesce: true }),
			storage: r2({ binding: "MEDIA" }),
			plugins: [xanoService(), brandStudio()],
		}),
	],
	devToolbar: { enabled: false },
});

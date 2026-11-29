// Admin page for the brand-studio plugin (index.ts): CRM Sync's Brand Studio for this
// site's brand, inside the EmDash admin. Colors, type, buttons, hover and the "More
// variables" are edited there; Publish update writes the brand's theme.css, which the
// site's blocks load through /brand.css (refreshed within five minutes).
import { Button } from "@cloudflare/kumo";
import { ArrowSquareOut, ArrowsClockwise } from "@phosphor-icons/react";
import type { PluginAdminExports } from "emdash";
import { apiFetch, parseApiResponse } from "emdash/plugin-utils";
import * as React from "react";
const HOST = "https://crm-sync.dev";
const links = (slug: string) =>
	[
		["Open Brand Studio in a new tab", `${HOST}/brand/${slug}/studio`],
		["Brand home", `${HOST}/brand/${slug}`],
		["Published theme.css", `${HOST}/brand/${slug}/theme.css`],
	] as const;

function CustomizePage() {
	// The slug is the site's BRAND_SLUG variable, read through this plugin's config route.
	const [BRAND_SLUG, setSlug] = React.useState<string | null>(null);
	React.useEffect(() => {
		apiFetch("/_emdash/api/plugins/brand-studio/config")
			.then((r) => parseApiResponse<{ slug: string }>(r))
			.then((d) => setSlug(d.slug || ""))
			.catch(() => setSlug(""));
	}, []);
	const [reloadKey, setReloadKey] = React.useState(0);
	const [refreshed, setRefreshed] = React.useState<string | null>(null);

	// /brand.css caches Brand Studio's theme for five minutes; ?refresh=1 skips that, so
	// the site shows a just-published update immediately (same call as /design/ makes).
	const refreshSite = React.useCallback(async () => {
		setRefreshed("Refreshing…");
		try {
			const r = await fetch("/brand.css?refresh=1", { cache: "no-store" });
			setRefreshed(r.ok ? `Site styles refreshed ${new Date().toLocaleTimeString()}` : `Refresh failed (${r.status})`);
		} catch (e) {
			setRefreshed(`Refresh failed: ${e instanceof Error ? e.message : String(e)}`);
		}
	}, []);

	if (BRAND_SLUG === null) return <p className="text-sm">Loading…</p>;
	if (!BRAND_SLUG)
		return (
			<p className="text-sm">
				No brand is set. Add <code>BRAND_SLUG</code> to <code>vars</code> in <code>wrangler.jsonc</code> (or{" "}
				<code>.dev.vars</code>) and redeploy.
			</p>
		);
	const STUDIO = `${HOST}/brand/${BRAND_SLUG}/studio`;
	const LINKS = links(BRAND_SLUG);

	return (
		<div className="space-y-6">
			<div className="flex flex-wrap items-center justify-between gap-3">
				<div>
					<h1 className="text-3xl font-bold">Customize</h1>
					<p className="text-muted-foreground mt-1 text-sm">
						Brand <code>{BRAND_SLUG}</code> in CRM Sync's Brand Studio. Edit the look, then click{" "}
						<strong>Publish update</strong>; the site's blocks pick it up within five minutes, or now with Refresh site styles.
					</p>
				</div>
				<div className="flex gap-2">
					<Button variant="secondary" icon={<ArrowsClockwise />} onClick={() => void refreshSite()}>
						Refresh site styles
					</Button>
					<Button variant="secondary" icon={<ArrowSquareOut />} onClick={() => window.open(STUDIO, "_blank", "noopener")}>
						New tab
					</Button>
				</div>
			</div>
			{refreshed && <p className="text-sm">{refreshed}</p>}

			<div className="overflow-hidden rounded-lg border bg-kumo-base">
				<iframe
					key={reloadKey}
					src={STUDIO}
					title={`Brand Studio · ${BRAND_SLUG}`}
					style={{ width: "100%", height: "80vh", border: 0, display: "block" }}
					allow="clipboard-write"
				/>
			</div>

			<div className="flex flex-wrap items-center justify-between gap-3 text-sm">
				<div className="space-x-4">
					{LINKS.map(([label, href]) => (
						<a key={href} href={href} target="_blank" rel="noopener noreferrer" className="underline">
							{label}
						</a>
					))}
				</div>
				<button type="button" className="underline" onClick={() => setReloadKey((k) => k + 1)}>
					Reload the Studio
				</button>
			</div>
			<p className="text-muted-foreground text-sm">
				Publishing needs a CRM Sync sign-in with editor rights for this brand; previewing doesn't. If signing in inside the
				frame is blocked by your browser, use New tab.
			</p>
		</div>
	);
}

export const pages: PluginAdminExports["pages"] = {
	"/customize": CustomizePage,
};

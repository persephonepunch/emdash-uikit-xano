// Admin page for the xano-service plugin (index.ts).
import { Badge, Banner, Button, Loader } from "@cloudflare/kumo";
import { ArrowsClockwise } from "@phosphor-icons/react";
import type { PluginAdminExports } from "emdash";
import { apiFetch, parseApiResponse } from "emdash/plugin-utils";
import * as React from "react";

const LINKS = [
	["Xano: API groups and endpoints", "https://docs.xano.com/the-function-stack/building-with-visual-development/apis"],
	["Cloudflare Turnstile: server-side validation", "https://developers.cloudflare.com/turnstile/get-started/server-side-validation/"],
] as const;

interface Health {
	version?: string;
	started_at?: number;
	xano?: string;
	routes?: string[];
	cache_seconds?: number;
	timeout_seconds?: number;
	cached_responses?: number;
}
interface Status {
	url: string;
	reachable: boolean;
	status: number;
	latency_ms: number;
	health: Health | null;
	error: string | null;
	checked_at: string;
}

function ago(unixSeconds?: number) {
	if (!unixSeconds) return "unknown";
	const minutes = Math.round((Date.now() / 1000 - unixSeconds) / 60);
	const when = new Date(unixSeconds * 1000).toLocaleString();
	if (minutes < 1) return `just now (${when})`;
	if (minutes < 90) return `${minutes} min ago (${when})`;
	return `${Math.round(minutes / 60)} h ago (${when})`;
}

function StatusPage() {
	const [status, setStatus] = React.useState<Status | null>(null);
	const [loading, setLoading] = React.useState(true);
	const [error, setError] = React.useState<string | null>(null);

	const load = React.useCallback(async () => {
		setLoading(true);
		setError(null);
		try {
			const response = await apiFetch("/_emdash/api/plugins/xano-service/status");
			setStatus(await parseApiResponse<Status>(response, "Could not check the service"));
		} catch (e) {
			setError(e instanceof Error ? e.message : String(e));
		} finally {
			setLoading(false);
		}
	}, []);

	React.useEffect(() => {
		void load();
	}, [load]);

	const h = status?.health;
	return (
		<div className="space-y-6">
			<div className="flex items-center justify-between gap-3">
				<h1 className="text-3xl font-bold">Xano service</h1>
				<Button variant="secondary" icon={<ArrowsClockwise />} onClick={() => void load()} disabled={loading}>
					Check again
				</Button>
			</div>
			<p className="text-muted-foreground text-sm">
				The Rust service (Axum on Cloudflare Containers) that the Xano list and Xano form blocks call. It only
				forwards the endpoints listed below.
			</p>

			{loading && !status && (
				<div className="flex items-center gap-2">
					<Loader size="sm" /> Checking…
				</div>
			)}
			{error && <Banner variant="error" title="Could not check the service" description={error} />}

			{status && (
				<div className="rounded-lg border bg-kumo-base p-6">
					<div className="mb-4 flex items-center gap-3">
						<Badge variant={status.reachable ? "success" : "error"}>{status.reachable ? "Up" : "Down"}</Badge>
						<span className="text-muted-foreground text-sm">
							Answered in {status.latency_ms} ms
							{status.reachable && status.latency_ms > 1500 ? " (the container was asleep and had to start)" : ""}
						</span>
					</div>
					{!status.reachable && (
						<div className="mb-4">
							<Banner
								variant="error"
								title={status.status ? `HTTP ${status.status}` : "No response"}
								description={status.error ?? "The service did not answer."}
							/>
						</div>
					)}
					{h && (
						<div className="space-y-3 text-sm">
							<div>
								<strong>Container started:</strong> {ago(h.started_at)}
							</div>
							<div>
								<strong>Version:</strong> {h.version ?? "unknown"}
							</div>
							<div>
								<strong>Xano instance:</strong> {h.xano ?? "unknown"}
							</div>
							<div>
								<strong>Cache:</strong>{" "}
								{h.cache_seconds ? `${h.cache_seconds} s for anonymous GETs (${h.cached_responses ?? 0} cached now)` : "off"}
								{h.timeout_seconds ? ` · timeout ${h.timeout_seconds} s` : ""}
							</div>
							<div>
								<strong>Enabled endpoints</strong> (use these in Xano blocks):
								{h.routes?.length ? (
									<div className="mt-2 space-y-2">
										{h.routes.map((r) => (
											<div key={r} className="rounded-md border p-3">
												<code>{r}</code>
											</div>
										))}
									</div>
								) : (
									<p className="text-muted-foreground text-sm">
										{h.routes ? "None." : "Not reported: the running container is an older build. It updates after the next deploy finishes rolling out."}
									</p>
								)}
							</div>
						</div>
					)}
					<p className="text-muted-foreground mt-4 text-sm">
						{status.url} · checked {new Date(status.checked_at).toLocaleTimeString()}
					</p>
				</div>
			)}

			<div className="rounded-lg border bg-kumo-base p-6">
				<h2 className="mb-1 text-lg font-semibold">Change the endpoints</h2>
				<p className="text-muted-foreground mb-4 text-sm">
					This page checks a forwarding service set with <code>XANO_PROXY_URL</code> (its <code>/health</code> route). The
					service decides which endpoints it forwards, for example <code>POST abc123/contact, GET abc123/news/*</code>.
					With <code>XANO_BASE_URL</code> instead, blocks call Xano directly and there is no service to check. Check what an
					endpoint returns before you use it in a list block.
				</p>
				<div className="space-y-2 text-sm">
					{LINKS.map(([label, href]) => (
						<div key={href}>
							<a href={href} target="_blank" rel="noopener noreferrer" className="underline">
								{label}
							</a>
						</div>
					))}
				</div>
			</div>
		</div>
	);
}

export const pages: PluginAdminExports["pages"] = {
	"/status": StatusPage,
};

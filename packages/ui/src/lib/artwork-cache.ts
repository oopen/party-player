const MAX_ENTRIES = 256;
const stateCache = new Map<string, 'loaded' | 'error'>();

export type ArtworkState = 'unknown' | 'loaded' | 'error';

export function artworkState(url: string): ArtworkState {
	return stateCache.get(url) ?? 'unknown';
}

export function rememberArtworkState(url: string, state: 'loaded' | 'error'): void {
	if (!url) return;
	if (stateCache.has(url)) stateCache.delete(url);
	stateCache.set(url, state);
	while (stateCache.size > MAX_ENTRIES) {
		const oldest = stateCache.keys().next().value;
		if (oldest == null) break;
		stateCache.delete(oldest);
	}
}

export function clearArtworkCache(): void {
	stateCache.clear();
}

export interface ArtworkUrlOptions {
	size?: 'sm' | 'md' | 'lg' | 'xl';
	format?: 'webp' | 'avif' | 'jpeg';
}

const PROVIDER_SAFE = new Set(['youtube', 'soundcloud']);

export function artworkUrl(
	provider: string | null | undefined,
	sourceId: string | null | undefined,
	options: ArtworkUrlOptions = {}
): string {
	const key = (provider ?? '').trim().toLowerCase();
	const id = (sourceId ?? '').trim();
	if (!key || !id || !PROVIDER_SAFE.has(key)) return '';
	const base = `/api/thumbnail/${encodeURIComponent(key)}/${encodeURIComponent(id)}`;
	const params = new URLSearchParams();
	if (options.size) params.set('size', options.size);
	if (options.format) params.set('format', options.format);
	const query = params.toString();
	return query ? `${base}?${query}` : base;
}

export function artworkVariantSize(variant: 'sm' | 'md' | 'lg' | 'xl'): number {
	return { sm: 96, md: 192, lg: 384, xl: 640 }[variant];
}

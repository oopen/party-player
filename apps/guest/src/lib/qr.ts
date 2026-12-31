/** Converts server-provided SVG markup into a CSP-safe data URI for `<img>`. */
export function formatQrDataUri(svg: string | null | undefined): string {
	if (typeof svg !== 'string') return '';
	let cleaned = svg.trim();
	if (!cleaned) return '';
	cleaned = cleaned
		.replace(/^\uFEFF/, '')
		.replace(/^<\?xml[\s\S]*?\?>\s*/i, '')
		.replace(/^<!DOCTYPE[^>]*>\s*/i, '')
		.replace(/^(?:<!--[\s\S]*?-->\s*)+/, '')
		.trim();
	if (!cleaned.toLowerCase().startsWith('<svg')) return '';
	return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(cleaned)}`;
}

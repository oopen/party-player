import { describe, expect, it } from 'vitest';
import { formatQrDataUri } from '../src/lib/qr';

describe('formatQrDataUri', () => {
	it('encodes plain SVG markup as an image data URI', () => {
		const uri = formatQrDataUri('<svg xmlns="http://www.w3.org/2000/svg"></svg>');
		expect(uri).toMatch(/^data:image\/svg\+xml;charset=utf-8,/);
		expect(decodeURIComponent(uri.split(',')[1])).toBe(
			'<svg xmlns="http://www.w3.org/2000/svg"></svg>'
		);
	});

	it('accepts XML-prefixed, doctype-prefixed and whitespace-padded SVG markup', () => {
		for (const source of [
			'\ufeff  <?xml version="1.0" encoding="UTF-8"?>\n<svg viewBox="0 0 10 10"></svg>',
			'<?xml version="1.0"?><svg></svg>',
			'<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "x"><svg></svg>',
			'<!-- generated -->\n<svg></svg>'
		]) {
			const uri = formatQrDataUri(source);
			expect(uri).toMatch(/^data:image\/svg\+xml;charset=utf-8,/);
			const decoded = decodeURIComponent(uri.split(',')[1]);
			expect(decoded.startsWith('<svg')).toBe(true);
			expect(decoded).not.toContain('<?xml');
		}
	});

	it('rejects empty and non-SVG input', () => {
		expect(formatQrDataUri(null)).toBe('');
		expect(formatQrDataUri('')).toBe('');
		expect(formatQrDataUri('<div></div>')).toBe('');
		expect(formatQrDataUri('data:image/svg+xml;base64,abc')).toBe('');
	});
});

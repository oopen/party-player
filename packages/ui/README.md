# `@party-player/ui`

Shared Svelte 5 + Tailwind CSS v4 + `@lucide/svelte` design system for the Party Player
Master, Guest and TV apps.

## Design tokens and styles

Import the Tailwind entry once from an app stylesheet and point `@source` at this package
(or rely on the `@source '../'` directive in `base.css`):

```css
@import '@party-player/ui/styles/theme.css';
@source '../../../packages/ui/src';
```

- `src/styles/tokens.css` is the single token source: dark ink surfaces, text/border,
  accent gradient, semantic/provider colors, system font stack, radii, compact elevation,
  z-index layers, motion durations/easings, focus ring, 44 px touch target and safe-area
  variables. Colors/radii/shadows are mapped into Tailwind v4 with `@theme`.
- `src/styles/theme.css` imports Tailwind, tokens and base styles.
- `src/styles/base.css` contains resets, focus-visible ring, `[hidden]` enforcement,
  safe-area helpers (`.pp-safe-top`, `.pp-safe-bottom`, `.pp-safe-x`), `.pp-touch`,
  `.pp-dvh`, CSSOM-driven progress variables, deterministic gradient classes, reduced-motion
  rules and native slider styling.
- There is no `backdrop-filter` and no large `filter: blur`; surfaces use solid/translucent
  gradients. Motion is limited to short transform/opacity transitions. System fonts only —
  no external font/CDN requests.

## Component catalog

Primitives: `Button`, `IconButton`, `Badge`, `Chip`, `Surface`/`Panel`, `Input`,
`SearchField` (combobox suggestions with roving active descendant), `Tabs` (roving
tabindex + arrow keys), `Tooltip`, `DropdownMenu`, `Switch`, `Slider`, `Progress`,
`Skeleton`, `Spinner`, `EmptyState`, `Avatar`, `ToastRegion` + `createToastStore`.
Overlays: `Dialog`/`Modal`, `Sheet`, `ConfirmDialog`. Media/domain: `TrackArtwork`,
`NowPlayingBackdrop`, `WaveformProgress`, `NowPlayingDeck` (`compact`/`expanded`/`screen`),
`QueueList`, `MemberList`, `SkipVotePanel`, `QualityBadge`, `SearchResultRow`,
`SearchWorkspace`, `TrackStatusBadges`, `SearchSourceBadges`, `NotificationList`,
`VirtualList`, `AppHeader`, `BottomNav`.

Components are consumed from source (`"svelte": "./src/lib/index.ts"`); app Vite builds
compile Svelte/Tailwind directly. No component imports Tauri APIs. Host-only Master actions
(volume, host remove, lyrics toggle, expand) are passed as snippets at call sites; they are
never part of shared component code or the Guest bundle. Guest/Screen receive read-only
waveform/progress and guest-safe like/skip actions only.

## Accessibility rules

- Semantic landmarks/headings, visible focus rings (`:focus-visible`), 44×44 CSS px touch
  targets on Guest.
- Dialogs/sheets trap focus, focus the initial target, close on Escape, restore focus and
  lock body scroll; safe-area padding and `100dvh` constraints are built in.
- Tabs and BottomNav use roving tabindex and arrow/Home/End keys; SearchField uses the
  combobox/listbox/option pattern with `aria-activedescendant`.
- Status updates use polite live regions (`AppHeader`, `ToastRegion`); errors use `alert`.
- `prefers-reduced-motion` disables animations/transitions/scroll-behavior.

## Strict CSP and inline styles

The guest listener serves `style-src 'self'` and `script-src 'self'` without
`unsafe-inline`/`unsafe-eval`. Components never emit static HTML `style=` attributes and
never use `{@html}`. Dynamic sizing/progress is applied through CSSOM custom properties
(`element.style.setProperty`) or SVG attributes, which browsers allow under strict CSP.
Generated HTML ships only external module scripts/styles; Vite extracts all CSS.

### Bits UI evaluation (FR-002)

`bits-ui` **2.24.4** (stable, MIT, Svelte 5) was evaluated against the official API/source
patterns for dialogs, sheets, tabs, menus, switches, sliders, progress and tooltips. Its
floating/portal primitives position elements and expose CSS-variable driven sizes through
inline `style` attributes/properties, which conflict with the strict CSP requirement
(`style-src 'self'`, no `unsafe-inline`). Bits UI is therefore **not adopted**; the
dialog/sheet/tabs/menu/switch/slider/progress primitives above are Svelte 5 wrappers with a
native-`<dialog>`-equivalent focus trap/restore implementation and the same package API, so
app call sites stay isolated if the decision is revisited.

## i18n

`src/lib/i18n/svelte.svelte.ts` is a thin reactive rune adapter over
`@party-player/shared/i18n`. Call `provideI18n()` once in the app root and `useI18n()` in
components; tests/components rendered without a provider fall back to the English source
catalog. No component hardcodes user-facing strings; add keys to
`packages/shared/src/i18n/en.ts`.

## Tests

`pnpm --dir packages/ui test` runs Vitest + `@testing-library/svelte` + user-event + jsdom +
axe-core. Tests cover rendering, keyboard/focus/ARIA, confirm dialogs, toast caps, virtual
windowing and CSP/reduced-motion source constraints.

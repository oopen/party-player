# Party Player Master app

This directory contains the Tauri 2 + SvelteKit 3 Master application: the host console,
mobile layout, native backend commands, updater integration and party-screen window.

All development commands run through the repository root [`justfile`](../../justfile):

```bash
just dev-native       # run with Vite HMR
just check-all        # quality gates and tests
just build-web        # build the SvelteKit frontend
just build-tauri-debug
```

See [the documentation index](../../docs/README.md) and
[developer setup](../../docs/developer/setup.md). Do not run frontend/native commands
directly as a workflow entry point; add or use a root `just` recipe.

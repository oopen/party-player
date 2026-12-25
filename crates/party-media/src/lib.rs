//! `party-media` — media search and metadata providers for party-player.
//!
//! This first vertical slice covers search and metadata only:
//!
//! - [`YtDlpProvider`] runs a managed `yt-dlp` binary without a shell and parses
//!   `ytsearch<limit>:<query>` JSON-lines output into [`SearchResult`] values.
//! - [`InvidiousProvider`] is an optional provider, disabled by default and constructed only when
//!   the Host explicitly configures an instance URL. It never rotates instances or consumes
//!   public instance lists.
//!
//! Audio download, caching, loudness analysis and rhythm analysis are not part of this crate yet.
//! The test suite is fully offline: yt-dlp execution is replaced by a fake [`CommandRunner`] and
//! Invidious requests by a fake [`HttpGet`].

pub mod invidious;
pub mod provider;
pub mod yt_dlp;

pub use invidious::{
    DEFAULT_TIMEOUT_SECS, HttpGet, HttpResponse, InvidiousConfig, InvidiousHealth,
    InvidiousProvider, UreqHttpGet,
};
pub use provider::{
    MAX_QUERY_CHARS, MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT, MediaError, MediaProvider, SearchRequest,
    SearchResult, ValidatedSearch,
};
pub use yt_dlp::{CommandOutput, CommandRunner, ProcessRunner, YtDlpProvider};

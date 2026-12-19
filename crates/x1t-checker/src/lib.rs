//! TikTok video analytics inspector, formatter, and CDN stream downloader.

pub mod best_times;
pub mod cookies;
pub mod downloader;
pub mod formatter;
pub mod inspector;
pub mod transport;

pub use best_times::{
    fetch_best_times, format_best_times_text, normalize_handle, parse_ytdlp_lines, rank_best_times,
    resolve_best_times_target, BestTimeSlot, BestTimesReport, BestTimesTarget,
    VideoEngagementInput,
};

pub use cookies::{is_cookie_domain_allowed, load_cookie_file, load_cookies, parse_cookie_string};
pub use downloader::{download_cdn, download_cdn_with_transport};
pub use formatter::{format_count, format_date, format_duration, format_json, format_text};
pub use inspector::{
    build_result, extract_item_from_html, inspect_tiktok, inspect_tiktok_with_transport,
    resolve_url_with_transport, solve_waf_challenge, strip_urls, InspectOptions,
};
pub use transport::{
    build_default_transport, build_transport, resolve_transport_kind, transport_kind_from_env,
    ExternalTlsTransport, HttpResponse, HttpTransport, RequestOptions, ReqwestTransport,
    TransportKind, ENV_TLS_BINARY,
};

use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;
use tokio::process::Command;
use x1t_core::{Result, X1tError};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const DEFAULT_YTDLP_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoEngagementInput {
    pub timestamp: i64,
    pub views: u64,
    pub likes: u64,
    pub comments: u64,
    pub reposts: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BestTimeSlot {
    pub weekday: String,
    pub hour: u32,
    pub avg_engagement: f64,
    pub post_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BestTimesReport {
    pub handle: String,
    pub analyzed_videos: usize,
    pub slots: Vec<BestTimeSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BestTimesTarget {
    UserPlaylist {
        ytdlp_input: String,
        label: String,
        is_handle: bool,
    },
    VideoResolve {
        video_url: String,
    },
}

pub fn normalize_handle(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_start_matches('@').trim();
    if trimmed.is_empty()
        || trimmed.contains(char::is_whitespace)
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(X1tError::Usage(format!(
            "invalid TikTok handle {raw:?}; pass @handle, a TikTok video URL, or tiktokuser:<channel_id>"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn resolve_best_times_target(raw: &str) -> Result<BestTimesTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(X1tError::Usage(
            "empty input; pass @handle, a TikTok video URL, or tiktokuser:<channel_id>".into(),
        ));
    }

    if let Some(cid) = trimmed.strip_prefix("tiktokuser:") {
        let cid = cid.trim();
        if cid.is_empty() || cid.contains(char::is_whitespace) {
            return Err(X1tError::Usage(format!(
                "invalid tiktokuser target {raw:?}; expected tiktokuser:<channel_id>"
            )));
        }
        return Ok(BestTimesTarget::UserPlaylist {
            ytdlp_input: format!("tiktokuser:{cid}"),
            label: cid.to_string(),
            is_handle: false,
        });
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("/video/")
            || lower.contains("vt.tiktok.com")
            || lower.contains("vm.tiktok.com")
        {
            return Ok(BestTimesTarget::VideoResolve {
                video_url: trimmed.to_string(),
            });
        }
        if let Some(after_at) = trimmed.split("/@").nth(1) {
            let handle_part = after_at.split(['/', '?', '#']).next().unwrap_or("");
            let handle = normalize_handle(handle_part)?;
            return Ok(BestTimesTarget::UserPlaylist {
                ytdlp_input: format!("https://www.tiktok.com/@{handle}"),
                label: handle,
                is_handle: true,
            });
        }
        return Err(X1tError::Usage(format!(
            "unsupported TikTok URL {raw:?}; pass a video URL, profile URL, @handle, or tiktokuser:<channel_id>"
        )));
    }

    let handle = normalize_handle(trimmed)?;
    Ok(BestTimesTarget::UserPlaylist {
        ytdlp_input: format!("https://www.tiktok.com/@{handle}"),
        label: handle,
        is_handle: true,
    })
}

fn json_u64(val: Option<&Value>) -> u64 {
    val.and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_i64().filter(|&n| n >= 0).map(|n| n as u64))
            .or_else(|| {
                v.as_f64()
                    .filter(|&f| f.is_finite() && f >= 0.0)
                    .map(|f| f as u64)
            })
    })
    .unwrap_or(0)
}

fn json_timestamp(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    v.as_i64()
        .or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
        .filter(|&ts| ts > 0)
}

pub fn parse_ytdlp_lines(stdout: &str) -> Vec<VideoEngagementInput> {
    let mut items = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(timestamp) = json_timestamp(val.get("timestamp")) else {
            continue;
        };
        let views = json_u64(val.get("view_count"));
        if views == 0 {
            continue;
        }
        items.push(VideoEngagementInput {
            timestamp,
            views,
            likes: json_u64(val.get("like_count")),
            comments: json_u64(val.get("comment_count")),
            reposts: json_u64(val.get("repost_count")),
        });
    }
    items
}

fn extract_uploader_from_lines(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(u) = val.get("uploader").and_then(Value::as_str).map(str::trim) {
            if !u.is_empty() {
                return Some(u.trim_start_matches('@').to_string());
            }
        }
    }
    None
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

pub fn rank_best_times(handle: &str, videos: &[VideoEngagementInput]) -> BestTimesReport {
    let bangkok = FixedOffset::east_opt(7 * 3600).expect("valid UTC+7 offset");
    let mut buckets: BTreeMap<(u8, u32), (f64, usize, &'static str)> = BTreeMap::new();
    let mut analyzed_videos = 0usize;

    for v in videos {
        if v.views == 0 {
            continue;
        }
        let Some(dt_utc) = DateTime::<Utc>::from_timestamp(v.timestamp, 0) else {
            continue;
        };
        let dt = dt_utc.with_timezone(&bangkok);
        let engagement = (v.likes + v.comments + v.reposts) as f64 / v.views as f64 * 100.0;
        let wd = dt.weekday();
        let key = (wd.num_days_from_monday() as u8, dt.hour());
        let entry = buckets.entry(key).or_insert((0.0, 0, weekday_name(wd)));
        entry.0 += engagement;
        entry.1 += 1;
        analyzed_videos += 1;
    }

    let mut slots: Vec<BestTimeSlot> = buckets
        .into_iter()
        .map(|((_, hour), (sum, count, wd_name))| BestTimeSlot {
            weekday: wd_name.to_string(),
            hour,
            avg_engagement: sum / count as f64,
            post_count: count,
        })
        .collect();

    slots.sort_by(|a, b| {
        b.avg_engagement
            .total_cmp(&a.avg_engagement)
            .then_with(|| b.post_count.cmp(&a.post_count))
            .then_with(|| a.weekday.cmp(&b.weekday))
            .then_with(|| a.hour.cmp(&b.hour))
    });
    slots.truncate(5);

    BestTimesReport {
        handle: handle.trim_start_matches('@').to_string(),
        analyzed_videos,
        slots,
    }
}

pub fn format_best_times_text(report: &BestTimesReport) -> String {
    let mut lines = vec![format!("Best times — @{}", report.handle)];
    if report.slots.is_empty() {
        lines.push(format!(
            "No eligible videos found ({} videos analysed).",
            report.analyzed_videos
        ));
        return lines.join("\n");
    }

    lines.push(format!(
        "Ranked by average engagement across **{}** recent videos.",
        report.analyzed_videos
    ));
    for (idx, slot) in report.slots.iter().enumerate() {
        let end_hour = (slot.hour + 1) % 24;
        lines.push(format!(
            "**{}. {} {:02}:00–{:02}:00 UTC+7**",
            idx + 1,
            slot.weekday,
            slot.hour,
            end_hour
        ));
        lines.push(format!(
            "— {:.2}% avg · {} posts",
            slot.avg_engagement, slot.post_count
        ));
    }
    lines.push(format!(
        "{} videos analysed · times in UTC+7 (Bangkok)",
        report.analyzed_videos
    ));
    lines.join("\n")
}

async fn run_ytdlp(
    yt_dlp_path: &Path,
    args: &[String],
    cookies_file: Option<&Path>,
    context_label: &str,
) -> Result<Output> {
    let mut cmd = Command::new(yt_dlp_path);
    cmd.args(args);
    if let Some(cf) = cookies_file.filter(|p| p.is_file()) {
        cmd.arg("--cookies").arg(cf);
    }
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    tokio::time::timeout(
        Duration::from_secs(DEFAULT_YTDLP_TIMEOUT_SECS),
        cmd.output(),
    )
    .await
    .map_err(|_| X1tError::Network(format!("yt-dlp timed out for {context_label}")))?
    .map_err(|e| X1tError::Network(format!("failed to run yt-dlp: {e}")))
}

fn last_non_empty_line(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .unwrap_or("yt-dlp exited with an error")
        .trim()
        .to_string()
}

pub async fn fetch_best_times(
    yt_dlp_path: &Path,
    raw_input: &str,
    limit: usize,
    cookies_file: Option<&Path>,
) -> Result<BestTimesReport> {
    let limit = limit.clamp(1, 100);
    let (ytdlp_input, label, is_handle) = match resolve_best_times_target(raw_input)? {
        BestTimesTarget::UserPlaylist {
            ytdlp_input,
            label,
            is_handle,
        } => (ytdlp_input, label, is_handle),
        BestTimesTarget::VideoResolve { video_url } => {
            let transport = crate::build_default_transport()?;
            let cookies = crate::load_cookies(cookies_file, None)?;
            let timeout = Duration::from_secs(30);
            let (canonical_url, video_id) = crate::resolve_url_with_transport(
                transport.as_ref(),
                &video_url,
                timeout,
                &cookies,
            )
            .await?;
            let web_item = crate::inspector::fetch_web_item(
                transport.as_ref(),
                &canonical_url,
                timeout,
                &cookies,
                1,
            )
            .await
            .ok();
            let web_sec_uid = web_item
                .as_ref()
                .and_then(|w| w.get("author"))
                .and_then(|a| a.get("secUid"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let cid = if let Some(cid) = web_sec_uid {
                cid
            } else {
                let region = web_item
                    .as_ref()
                    .and_then(|w| {
                        w.get("locationCreated")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                    })
                    .map(|s| s.to_ascii_uppercase())
                    .unwrap_or_else(|| "US".into());
                let item = crate::inspector::fetch_mobile_item(
                    transport.as_ref(),
                    &video_id,
                    &region,
                    timeout,
                    &cookies,
                )
                .await?;
                item.get("author")
                    .and_then(|a| a.get("sec_uid"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        X1tError::Unavailable(
                            "TikTok mobile API response did not include author.sec_uid".into(),
                        )
                    })?
                    .to_string()
            };
            (format!("tiktokuser:{cid}"), cid, false)
        }
    };

    let dump_args = vec![
        "--dump-json".to_string(),
        "--playlist-end".to_string(),
        limit.to_string(),
        "--no-warnings".to_string(),
        ytdlp_input,
    ];
    let output = run_ytdlp(yt_dlp_path, &dump_args, cookies_file, &label).await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let videos = parse_ytdlp_lines(&stdout);

    if videos.is_empty() && !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_handle && stderr.contains("Unable to extract secondary user ID") {
            return Err(X1tError::Network(format!(
                "TikTok blocked @{label} (Unable to extract secondary user ID). Paste any video URL from this creator, use tiktokuser:<channel_id>, or pass --cookies."
            )));
        }
        let detail = last_non_empty_line(&output.stderr);
        return Err(X1tError::Network(format!(
            "failed to fetch @{label}: {detail}"
        )));
    }

    let display_handle = if !is_handle {
        extract_uploader_from_lines(&stdout).unwrap_or(label)
    } else {
        label
    };
    Ok(rank_best_times(&display_handle, &videos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_best_times_target_handles_all_three_forms() {
        assert_eq!(
            resolve_best_times_target("tiktokuser:MS4wLjABAAAA123").unwrap(),
            BestTimesTarget::UserPlaylist {
                ytdlp_input: "tiktokuser:MS4wLjABAAAA123".into(),
                label: "MS4wLjABAAAA123".into(),
                is_handle: false,
            }
        );
        assert_eq!(
            resolve_best_times_target("https://vt.tiktok.com/ZSpc581uV/").unwrap(),
            BestTimesTarget::VideoResolve {
                video_url: "https://vt.tiktok.com/ZSpc581uV/".into(),
            }
        );
        assert_eq!(
            resolve_best_times_target("https://www.tiktok.com/@creator/video/123").unwrap(),
            BestTimesTarget::VideoResolve {
                video_url: "https://www.tiktok.com/@creator/video/123".into(),
            }
        );
        assert_eq!(
            resolve_best_times_target("@creator").unwrap(),
            BestTimesTarget::UserPlaylist {
                ytdlp_input: "https://www.tiktok.com/@creator".into(),
                label: "creator".into(),
                is_handle: true,
            }
        );
    }

    #[test]
    fn parse_ytdlp_lines_filters_zero_views_and_missing_timestamp() {
        let raw = r#"
{"timestamp": 1704114000, "view_count": 1000, "like_count": 100, "comment_count": 10, "repost_count": 5}
{"timestamp": 1704114000, "view_count": 0, "like_count": 50}
{"view_count": 500, "like_count": 20}
{"timestamp": 1704117600, "view_count": 200}
not-json
"#;
        let parsed = parse_ytdlp_lines(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].views, 1000);
        assert_eq!(parsed[0].likes, 100);
        assert_eq!(parsed[0].comments, 10);
        assert_eq!(parsed[0].reposts, 5);
        assert_eq!(parsed[1].views, 200);
        assert_eq!(parsed[1].likes, 0);
        assert_eq!(parsed[1].comments, 0);
        assert_eq!(parsed[1].reposts, 0);
    }

    #[test]
    fn rank_best_times_sorts_descending_and_caps_at_five() {
        // 2024-01-01T00:00:00Z is Monday 07:00 UTC+7 (Bangkok) (1704067200)
        let base = 1_704_067_200i64;
        let videos = vec![
            VideoEngagementInput {
                timestamp: base,
                views: 100,
                likes: 10,
                comments: 0,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 600,
                views: 100,
                likes: 15,
                comments: 3,
                reposts: 2,
            },
            VideoEngagementInput {
                timestamp: base + 3600,
                views: 100,
                likes: 5,
                comments: 0,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 7200,
                views: 100,
                likes: 25,
                comments: 5,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 10800,
                views: 100,
                likes: 20,
                comments: 0,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 14400,
                views: 100,
                likes: 10,
                comments: 0,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 18000,
                views: 100,
                likes: 2,
                comments: 0,
                reposts: 0,
            },
            VideoEngagementInput {
                timestamp: base + 21600,
                views: 0,
                likes: 999,
                comments: 0,
                reposts: 0,
            },
        ];

        let report = rank_best_times("@creator", &videos);
        assert_eq!(report.handle, "creator");
        assert_eq!(report.analyzed_videos, 7);
        assert_eq!(report.slots.len(), 5);
        assert_eq!(report.slots[0].hour, 9);
        assert!((report.slots[0].avg_engagement - 30.0).abs() < 1e-6);
        assert_eq!(report.slots[1].hour, 10);
        assert_eq!(report.slots[2].hour, 7);
        assert_eq!(report.slots[2].post_count, 2);
        assert!((report.slots[2].avg_engagement - 15.0).abs() < 1e-6);
        assert_eq!(report.slots[3].hour, 11);
        assert_eq!(report.slots[4].hour, 8);

        let text = format_best_times_text(&report);
        assert!(text.contains("Best times — @creator"));
        assert!(text.contains("**1. Monday 09:00–10:00 UTC+7**"));
        assert!(text.contains("7 videos analysed · times in UTC+7 (Bangkok)"));
    }

    #[test]
    fn rank_best_times_handles_empty_input() {
        let report = rank_best_times("empty_user", &[]);
        assert_eq!(report.analyzed_videos, 0);
        assert!(report.slots.is_empty());
        let text = format_best_times_text(&report);
        assert!(text.contains("No eligible videos found"));
    }
}

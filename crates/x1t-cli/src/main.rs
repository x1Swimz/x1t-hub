//! x1t-cli: Unified CLI matching `engine/x1t_cli.py` 1:1.

use clap::{ArgAction, Args, Parser, Subcommand};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use x1t_checker::{
    download_cdn, fetch_best_times, format_best_times_text, format_json as checker_format_json,
    format_text as checker_format_text, inspect_tiktok, load_cookies, InspectOptions,
};
use x1t_core::fps_types::{
    FpsPatchResponse, PatchFileEntry, PatchRequest, ProbeResponse, UndoResponse,
    DEFAULT_PROFILE_ID, SUPPORTED_EXTENSIONS, VALID_PROFILES,
};
use x1t_core::history::load_history;
use x1t_core::settings::FpsSettings;
use x1t_core::{Result, X1tError};
use x1t_fps::patcher::{
    output_base_for, patch_with_staging, platform_export_template, undo_job, PatchEvent,
};
use x1t_fps::prober::probe;
use x1t_fps::profiles::evaluate_readiness;
use x1t_fps::strategies::get_strategy;
use x1t_fps::{locate_ffmpeg_paths, probe_and_score, FFmpegPaths};

const FPS_VERSION: &str = "2.5.2";
const DEFAULT_TIMESCALE: u32 = 60_000;

#[derive(Parser)]
#[command(
    name = "x1t-cli",
    about = "X1T Hub CLI (FPS Patcher, TikTok Checker, CDN Downloader).",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: TopCommand,
}

#[derive(Subcommand)]
enum TopCommand {
    /// FPS Patcher commands.
    Fps {
        #[command(subcommand)]
        command: FpsCommand,
    },
    /// Read or update FPS Patcher settings.
    FpsSettings {
        #[command(subcommand)]
        command: FpsSettingsCommand,
    },
    /// Inspect TikTok video analytics and stream quality.
    Checker(CheckerArgs),
    /// Rank a creator's top 5 posting time slots (UTC+7 Bangkok) by average engagement.
    #[command(name = "best-times")]
    BestTimes(BestTimesArgs),
    /// Download a TikTok CDN HTTPS URL atomically.
    Download { url: String, out: String },
}

#[derive(Subcommand)]
enum FpsSettingsCommand {
    /// Print current settings as JSON.
    Get,
    /// Merge a JSON object patch into settings and print updated JSON.
    Set { json_patch: String },
}

#[derive(Subcommand)]
enum FpsCommand {
    /// Patch one or more videos.
    Patch(PatchArgs),
    /// Print probe metadata for one video.
    Probe {
        input: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Readiness score for one video and profile.
    Score {
        input: PathBuf,
        #[arg(long, default_value = "generic")]
        profile: String,
        #[arg(long)]
        json: bool,
    },
    /// Probe metadata and readiness score in one call.
    ProbeAndScore {
        input: PathBuf,
        #[arg(long, default_value = "generic")]
        profile: String,
        #[arg(long)]
        json: bool,
    },
    /// List recent patch jobs.
    History {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Restore a patch job's output from its backup.
    Undo {
        job_id: Option<String>,
        #[arg(long)]
        last: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct PatchArgs {
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    #[arg(long)]
    preset: Option<String>,
    #[arg(long)]
    timescale: Option<u32>,
    #[arg(long)]
    strategy: Option<String>,
    #[arg(long, default_value = "cpu-2pass")]
    haze_mode: String,
    #[arg(long)]
    template: Option<String>,
    #[arg(long, conflicts_with = "platforms")]
    profile: Option<String>,
    #[arg(long, conflicts_with = "profile")]
    platforms: Option<String>,
    #[arg(long)]
    output: Option<PathBuf>,

    #[arg(long, action = ArgAction::SetTrue)]
    normalize_audio: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_normalize_audio: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    cap_bitrate: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_cap_bitrate: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    fix_vfr: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_fix_vfr: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    fix_codec: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_fix_codec: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    cap_resolution: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_cap_resolution: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    tag_bt709: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_tag_bt709: bool,

    #[arg(long, action = ArgAction::SetTrue)]
    scrub_metadata: bool,
    #[arg(long, action = ArgAction::SetTrue, hide = true)]
    no_scrub_metadata: bool,

    #[arg(long, conflicts_with = "auto_rename")]
    overwrite: bool,
    #[arg(long, conflicts_with = "overwrite")]
    auto_rename: bool,

    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct CheckerArgs {
    url: String,
    #[arg(long)]
    json: bool,
    #[arg(long)]
    pretty: bool,
    #[arg(long)]
    include_urls: bool,
    #[arg(long)]
    cookies: Option<PathBuf>,
    #[arg(long)]
    cookie: Option<String>,
    #[arg(long, default_value_t = 30.0)]
    timeout: f64,
    #[arg(long, default_value_t = 1)]
    retries: u32,
    #[arg(long, default_value = "th")]
    lang: String,
    #[arg(long)]
    debug: bool,
}

#[derive(Args)]
struct BestTimesArgs {
    /// Creator handle (e.g. @creator or creator).
    handle: String,
    #[arg(long, default_value_t = 24)]
    limit: usize,
    #[arg(long)]
    cookies: Option<PathBuf>,
    #[arg(long)]
    json: bool,
}

fn resolve_bool_flag(pos: bool, neg: bool, default: bool) -> bool {
    if neg {
        false
    } else if pos {
        true
    } else {
        default
    }
}

fn parse_preset_timescale(raw: &str) -> Result<u32> {
    let stripped = raw.trim().to_ascii_uppercase();
    let no_fps = stripped.replace("FPS", "");
    let key = no_fps.trim();
    match key {
        "60" => Ok(60_000),
        "120" => Ok(120_000),
        _ => Err(X1tError::Usage(format!(
            "unknown preset {raw:?}; use one of 60 FPS, 120 FPS"
        ))),
    }
}

fn validate_profile(profile: &str) -> Result<()> {
    if VALID_PROFILES.contains(&profile) {
        Ok(())
    } else {
        Err(X1tError::Usage(format!(
            "invalid profile {profile:?}; choose from: {}",
            VALID_PROFILES.join(", ")
        )))
    }
}

fn is_supported_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn check_supported(path: &Path) -> Result<()> {
    if is_supported_ext(path) {
        Ok(())
    } else {
        Err(X1tError::Usage(format!(
            "unsupported file type: {}",
            path.display()
        )))
    }
}

fn locate_ffmpeg_opt(settings: &FpsSettings) -> Option<FFmpegPaths> {
    let custom =
        (!settings.ffmpeg_dir.trim().is_empty()).then(|| Path::new(settings.ffmpeg_dir.trim()));
    locate_ffmpeg_paths(custom)
}

fn run_fps_settings(cmd: FpsSettingsCommand) -> Result<i32> {
    let mut settings = FpsSettings::load(None);
    match cmd {
        FpsSettingsCommand::Get => {
            println!("{}", serde_json::to_string(&settings)?);
            Ok(0)
        }
        FpsSettingsCommand::Set { json_patch } => {
            let parsed: Value = serde_json::from_str(&json_patch)
                .map_err(|e| X1tError::Usage(format!("invalid JSON patch: {e}")))?;
            let Some(obj) = parsed.as_object() else {
                return Err(X1tError::Usage(
                    "settings patch must be a JSON object".into(),
                ));
            };
            settings.apply_json_patch(obj)?;
            settings.save(None)?;
            let reloaded = FpsSettings::load(None);
            println!("{}", serde_json::to_string(&reloaded)?);
            Ok(0)
        }
    }
}

fn run_fps_probe(input: PathBuf, json_out: bool, settings: &FpsSettings) -> Result<i32> {
    if let Err(err) = check_supported(&input) {
        eprintln!("error: {err}");
        return Ok(2);
    }
    let ffmpeg = locate_ffmpeg_opt(settings);
    let info = match probe(&input, ffmpeg.as_ref().map(|p| p.ffprobe.as_path())) {
        Ok(i) => i,
        Err(err) => {
            eprintln!("probe failed: {err}");
            return Ok(1);
        }
    };
    if json_out {
        let payload = ProbeResponse {
            ok: true,
            command: "probe".into(),
            file: info.to_probe_file_json(),
        };
        println!("{}", serde_json::to_string(&payload)?);
    } else {
        println!("{}", info.path.display());
        println!(
            "  {} {}x{} {:.3} fps",
            info.codec,
            info.width,
            info.height,
            info.fps()
        );
        println!(
            "  duration {:.3}s  timescale {}",
            info.duration_s, info.timescale
        );
        if info.has_audio {
            println!(
                "  audio {} {} Hz {} ch",
                info.audio_codec.as_deref().unwrap_or("?"),
                info.audio_sample_rate
                    .map_or_else(|| "?".into(), |r| r.to_string()),
                info.audio_channels
                    .map_or_else(|| "?".into(), |c| c.to_string()),
            );
        }
        println!(
            "  color {} / {} / {}",
            info.color_primaries.as_deref().unwrap_or("-"),
            info.color_transfer.as_deref().unwrap_or("-"),
            info.color_space.as_deref().unwrap_or("-"),
        );
    }
    Ok(0)
}

fn run_fps_score(
    input: PathBuf,
    profile: String,
    json_out: bool,
    settings: &FpsSettings,
) -> Result<i32> {
    validate_profile(&profile)?;
    if let Err(err) = check_supported(&input) {
        eprintln!("error: {err}");
        return Ok(2);
    }
    let ffmpeg = locate_ffmpeg_opt(settings);
    let info = match probe(&input, ffmpeg.as_ref().map(|p| p.ffprobe.as_path())) {
        Ok(i) => i,
        Err(err) => {
            eprintln!("probe failed: {err}");
            return Ok(1);
        }
    };
    let report = evaluate_readiness(Some(&info), Some(&profile), info.file_size_bytes);
    if json_out {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!("{profile}: {} {}/100", report.status, report.score);
        for check in &report.checks {
            println!("  {}: {} — {}", check.label, check.status, check.detail);
            if !check.recommendation.is_empty() {
                println!("    {}", check.recommendation);
            }
        }
    }
    Ok(0)
}

fn run_fps_probe_and_score(
    input: PathBuf,
    profile: String,
    json_out: bool,
    settings: &FpsSettings,
) -> Result<i32> {
    validate_profile(&profile)?;
    if let Err(err) = check_supported(&input) {
        eprintln!("error: {err}");
        return Ok(2);
    }
    let custom_dir =
        (!settings.ffmpeg_dir.trim().is_empty()).then(|| Path::new(settings.ffmpeg_dir.trim()));
    let bundle = match probe_and_score(&input, Some(&profile), custom_dir) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("probe failed: {err}");
            return Ok(1);
        }
    };
    if json_out {
        println!("{}", serde_json::to_string(&bundle)?);
    } else {
        println!(
            "{}: {} {} {}/100",
            bundle.probe.file.path, bundle.score.profile, bundle.score.status, bundle.score.score
        );
    }
    Ok(0)
}

fn run_fps_history(limit: usize, json_out: bool) -> Result<i32> {
    let jobs = load_history(None, limit);
    if json_out {
        println!("{}", serde_json::to_string(&jobs)?);
    } else {
        for job in &jobs {
            let marker = if job.rolled_back {
                "  [rolled back]"
            } else {
                ""
            };
            println!("{}  {}  {}{marker}", job.timestamp, job.job_id, job.output);
        }
    }
    Ok(0)
}

fn run_fps_undo(job_id: Option<String>, last: bool, json_out: bool) -> Result<i32> {
    if job_id.is_some() && last {
        eprintln!("error: pass either a job id or --last, not both");
        return Ok(2);
    }
    let job = match undo_job(job_id.as_deref(), None) {
        Ok(j) => j,
        Err(err) => {
            eprintln!("error: {err}");
            return Ok(1);
        }
    };
    if json_out {
        let resp = UndoResponse {
            ok: true,
            command: "undo".into(),
            output: job.output.clone(),
            job,
        };
        println!("{}", serde_json::to_string(&resp)?);
    } else {
        println!("{}", job.output);
    }
    Ok(0)
}

fn spawn_ctrl_c_listener(cancel: Arc<AtomicBool>, force: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                cancel.store(true, Ordering::Relaxed);
                eprintln!("Cancelling... press Ctrl+C again to force-kill.");
                if tokio::signal::ctrl_c().await.is_ok() {
                    force.store(true, Ordering::Relaxed);
                    eprintln!("Force-killing...");
                }
            }
        });
    });
}

fn run_fps_patch(args: PatchArgs, settings: &FpsSettings) -> Result<i32> {
    let mut platforms_list: Option<Vec<String>> = None;
    if let Some(ref raw_plats) = args.platforms {
        let valid: Vec<&str> = VALID_PROFILES
            .iter()
            .copied()
            .filter(|&p| p != DEFAULT_PROFILE_ID)
            .collect();
        let mut parsed = Vec::new();
        for part in raw_plats.split(',').map(str::trim) {
            if !valid.contains(&part) {
                eprintln!(
                    "error: --platforms must be a comma-separated list of: {}",
                    valid.join(", ")
                );
                return Ok(2);
            }
            if !parsed.iter().any(|p| p == part) {
                parsed.push(part.to_string());
            }
        }
        platforms_list = Some(parsed);
    }
    if let Some(ref prof) = args.profile {
        validate_profile(prof)?;
    }

    let timescale = if let Some(ts) = args.timescale {
        if ts == 0 {
            eprintln!("error: --timescale must be positive");
            return Ok(2);
        }
        ts
    } else if let Some(ref preset) = args.preset {
        parse_preset_timescale(preset)?
    } else {
        DEFAULT_TIMESCALE
    };

    let strategy_name = args
        .strategy
        .clone()
        .unwrap_or_else(|| settings.strategy.clone());
    let active_strategy = get_strategy(&strategy_name)?;
    let haze_mode = x1t_core::fps_types::HazeMode::parse(&args.haze_mode).ok_or_else(|| {
        x1t_core::X1tError::Usage(format!(
            "invalid --haze-mode '{}'; expected direct, nvenc, or cpu-2pass",
            args.haze_mode
        ))
    })?;

    let mut filename_template = if let Some(ref tpl) = args.template {
        tpl.clone()
    } else if settings.use_filename_template {
        settings.filename_template.clone()
    } else {
        String::new()
    };

    let profile = args
        .profile
        .clone()
        .unwrap_or_else(|| settings.platform_profile.clone());

    let targets: Vec<String> = if let Some(plats) = platforms_list {
        plats
    } else if args.profile.is_none() && settings.export_platforms.len() > 1 {
        settings.export_platforms.clone()
    } else {
        vec![profile]
    };
    let multi = targets.len() > 1;
    if multi {
        filename_template = platform_export_template(&filename_template);
    }

    let overwrite = args.overwrite;
    let auto_rename = !overwrite;

    let is_staging_strategy = active_strategy.name == "zilem"
        || active_strategy.name == "zilem-mobile"
        || active_strategy.name == "zilem-v3"
        || active_strategy.name == "tiktok-ts-remux";
    let fix_codec = resolve_bool_flag(args.fix_codec, args.no_fix_codec, settings.auto_fix_codec);
    let fix_vfr = resolve_bool_flag(args.fix_vfr, args.no_fix_vfr, settings.auto_fix_vfr);
    let cap_resolution = resolve_bool_flag(
        args.cap_resolution,
        args.no_cap_resolution,
        settings.auto_cap_resolution,
    );
    let norm_audio = if is_staging_strategy {
        resolve_bool_flag(
            args.normalize_audio,
            args.no_normalize_audio,
            settings.auto_normalize_audio,
        )
    } else {
        args.normalize_audio && !args.no_normalize_audio
    };
    let cap_bitrate = if is_staging_strategy {
        resolve_bool_flag(
            args.cap_bitrate,
            args.no_cap_bitrate,
            settings.auto_cap_bitrate,
        )
    } else {
        args.cap_bitrate && !args.no_cap_bitrate
    };
    let fix_color_tag = args.tag_bt709 && !args.no_tag_bt709;
    let scrub_metadata = args.scrub_metadata && !args.no_scrub_metadata;

    let skips_preflight = active_strategy.name.starts_with("zilem")
        || active_strategy.name == "x1t-haze"
        || active_strategy.name.starts_with("tiktok-ts");
    if (fix_vfr || fix_codec || cap_resolution) && !skips_preflight {
        eprintln!(
            "[WARN] Lossy video re-encode enabled (VFR/codec/resolution auto-fix). \
             The video stream will be re-encoded to H.264."
        );
    }

    let ffmpeg = locate_ffmpeg_opt(settings);
    let cancel = Arc::new(AtomicBool::new(false));
    let force = Arc::new(AtomicBool::new(false));
    spawn_ctrl_c_listener(Arc::clone(&cancel), Arc::clone(&force));

    let mut files: Vec<PatchFileEntry> = Vec::new();
    let mut cancelled = false;

    for source in &args.inputs {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let out_dir = args.output.clone().unwrap_or_else(|| {
            if !settings.output_dir.trim().is_empty() {
                PathBuf::from(settings.output_dir.trim())
            } else {
                source
                    .parent()
                    .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
            }
        });

        let mut source_failed = false;
        for (target_idx, target) in targets.iter().enumerate() {
            if target_idx > 0 && cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let mut entry = PatchFileEntry {
                input: source.to_string_lossy().into_owned(),
                ok: false,
                output: None,
                error: None,
                platform: multi.then(|| target.clone()),
            };

            let mut req = PatchRequest::with_defaults(
                source.clone(),
                out_dir.clone(),
                timescale,
                strategy_name.clone(),
            );
            req.filename_template = filename_template.clone();
            req.platform_profile = target.clone();
            req.haze_mode = haze_mode;
            req.overwrite = overwrite;
            req.auto_rename = auto_rename;
            req.auto_normalize_audio = norm_audio;
            req.auto_cap_bitrate = cap_bitrate;
            req.auto_fix_vfr = fix_vfr;
            req.auto_fix_codec = fix_codec;
            req.auto_cap_resolution = cap_resolution;
            req.bitrate_target_mbps = settings.bitrate_target_mbps;
            req.fix_color_tag = fix_color_tag;
            req.scrub_metadata = scrub_metadata;
            req.verify_after = settings.verify_after;
            req.backup_original = settings.backup_original;
            req.preserve_mtime = settings.preserve_mtime;
            req.mask_diagnostic_paths = settings.mask_diagnostic_paths;
            req.extra_ffmpeg_args = settings.extra_ffmpeg_args.clone();
            req.v4_strict_lossless = settings.v4_strict_lossless;
            req.v4_preserve_video = settings.v4_preserve_video;
            req.v4_preserve_audio = settings.v4_preserve_audio;
            req.v4_sync_mvhd = settings.v4_sync_mvhd;
            req.v4_export_report = settings.v4_export_report;
            req.v4_dry_run = settings.v4_dry_run;
            req.bxd_padding_bytes = settings.bxd_padding_bytes;
            req.bxd_max_tail_ms = settings.bxd_max_tail_ms;

            // Ensure output base calculation matches if needed
            let _ = output_base_for(&req);

            match patch_with_staging(
                &req,
                ffmpeg.as_ref(),
                |ev| {
                    if let PatchEvent::Log { level, message } = ev {
                        eprintln!("[{level}] {message}");
                    }
                },
                Some(cancel.as_ref()),
                Some(force.as_ref()),
            ) {
                Ok(result) => {
                    entry.ok = true;
                    entry.output = Some(result.output.to_string_lossy().into_owned());
                    if !args.json {
                        if multi {
                            println!("Patched ({target}): {}", result.output.display());
                        } else {
                            println!("Patched: {}", result.output.display());
                        }
                    }
                    files.push(entry);
                }
                Err(X1tError::Cancelled) => {
                    entry.error = Some("cancelled".into());
                    files.push(entry);
                    cancelled = true;
                    break;
                }
                Err(err) => {
                    let msg = err.to_string();
                    entry.error = Some(msg.clone());
                    files.push(entry);
                    eprintln!("Failed: {}: {msg}", source.display());
                    source_failed = true;
                    break;
                }
            }
        }
        if cancelled {
            break;
        }
        if source_failed && settings.stop_on_error {
            break;
        }
    }

    let ok = !cancelled && !files.is_empty() && files.iter().all(|e| e.ok);
    if args.json {
        let resp = FpsPatchResponse {
            ok,
            command: "patch".into(),
            version: FPS_VERSION.into(),
            cancelled,
            files,
        };
        println!("{}", serde_json::to_string(&resp)?);
    }

    if cancelled {
        Ok(130)
    } else if ok {
        Ok(0)
    } else {
        Ok(1)
    }
}

async fn run_checker(args: CheckerArgs) -> i32 {
    if args.lang != "th" && args.lang != "en" {
        eprintln!("error: --lang must be 'th' or 'en'");
        return 2;
    }

    let cookies = match load_cookies(args.cookies.as_deref(), args.cookie.as_deref()) {
        Ok(c) => c,
        Err(X1tError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("error: {e}");
            return 2;
        }
        Err(err) => {
            eprintln!("error: {err}");
            return err.exit_code();
        }
    };

    let opts = InspectOptions {
        cookies_file: args.cookies,
        cookie_header: args.cookie,
        cookies,
        timeout_secs: args.timeout,
        retries: args.retries,
    };

    match inspect_tiktok(&args.url, &opts).await {
        Ok(result) => {
            if args.json {
                match checker_format_json(&result, args.include_urls, args.pretty) {
                    Ok(out) => {
                        println!("{out}");
                        0
                    }
                    Err(err) => {
                        eprintln!("error: {err}");
                        err.exit_code()
                    }
                }
            } else {
                println!(
                    "{}",
                    checker_format_text(&result, args.include_urls, &args.lang)
                );
                0
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            err.exit_code()
        }
    }
}

async fn run_best_times(args: BestTimesArgs) -> i32 {
    let Some(yt_dlp) = x1t_ud::yt_dlp_manager::locate_ytdlp_default() else {
        eprintln!("error: yt-dlp executable was not found in managed bin, sidecars/bin, or PATH");
        return 1;
    };
    match fetch_best_times(&yt_dlp, &args.handle, args.limit, args.cookies.as_deref()).await {
        Ok(report) => {
            if args.json {
                match serde_json::to_string_pretty(&report) {
                    Ok(out) => {
                        println!("{out}");
                        0
                    }
                    Err(err) => {
                        eprintln!("error: {err}");
                        1
                    }
                }
            } else {
                println!("{}", format_best_times_text(&report));
                0
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            err.exit_code()
        }
    }
}

async fn run_download(url: &str, out: &str) -> i32 {
    match download_cdn(url, Path::new(out)).await {
        Ok(()) => {
            println!("{out}");
            0
        }
        Err(err) => {
            eprintln!("error: {err}");
            err.exit_code()
        }
    }
}

fn dispatch() -> i32 {
    let raw_args: Vec<String> = std::env::args().collect();
    if raw_args.len() <= 1 {
        eprintln!(
            "usage: x1t-cli fps <args> | fps-settings <get|set> | checker <args> | download <url> <out>"
        );
        return 2;
    }

    // Intercept `fps-settings` with arbitrary extra/missing args to match Python's usage exit 2
    if raw_args.get(1).map(String::as_str) == Some("fps-settings") {
        let rest = &raw_args[2..];
        let cmd = match rest.first().map(String::as_str) {
            Some("get") if rest.len() == 1 => FpsSettingsCommand::Get,
            Some("set") if rest.len() >= 2 => FpsSettingsCommand::Set {
                json_patch: rest[1].clone(),
            },
            _ => {
                eprintln!("usage: x1t-cli fps-settings get | set <json>");
                return 2;
            }
        };
        return match run_fps_settings(cmd) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("error: {err}");
                err.exit_code()
            }
        };
    }

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(err) => {
            let code = if err.use_stderr() { 2 } else { 0 };
            let _ = err.print();
            return code;
        }
    };

    match cli.command {
        TopCommand::FpsSettings { command } => match run_fps_settings(command) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("error: {err}");
                err.exit_code()
            }
        },
        TopCommand::Fps { command } => {
            let settings = FpsSettings::load(None);
            let res = match command {
                FpsCommand::Probe { input, json } => run_fps_probe(input, json, &settings),
                FpsCommand::Score {
                    input,
                    profile,
                    json,
                } => run_fps_score(input, profile, json, &settings),
                FpsCommand::ProbeAndScore {
                    input,
                    profile,
                    json,
                } => run_fps_probe_and_score(input, profile, json, &settings),
                FpsCommand::History { limit, json } => run_fps_history(limit, json),
                FpsCommand::Undo { job_id, last, json } => run_fps_undo(job_id, last, json),
                FpsCommand::Patch(args) => run_fps_patch(args, &settings),
            };
            match res {
                Ok(code) => code,
                Err(err) => {
                    eprintln!("error: {err}");
                    err.exit_code()
                }
            }
        }
        TopCommand::Checker(args) => {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                eprintln!("error: failed to initialize async runtime");
                return 1;
            };
            rt.block_on(run_checker(args))
        }
        TopCommand::BestTimes(args) => {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                eprintln!("error: failed to initialize async runtime");
                return 1;
            };
            rt.block_on(run_best_times(args))
        }
        TopCommand::Download { url, out } => {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                eprintln!("error: failed to initialize async runtime");
                return 1;
            };
            rt.block_on(run_download(&url, &out))
        }
    }
}

fn main() -> ExitCode {
    let _ = json!(null);
    let code = dispatch();
    let clamped = u8::try_from(code).unwrap_or(1);
    ExitCode::from(clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_negative_and_positive_flags() {
        assert!(!resolve_bool_flag(true, true, true));
        assert!(resolve_bool_flag(true, false, false));
        assert!(resolve_bool_flag(false, false, true));
        assert!(!resolve_bool_flag(false, true, true));
    }

    #[test]
    fn parses_presets_and_rejects_unknown() {
        assert_eq!(parse_preset_timescale("60").expect("60"), 60_000);
        assert_eq!(parse_preset_timescale("120 FPS").expect("120"), 120_000);
        assert!(parse_preset_timescale("90").is_err());
    }

    #[test]
    fn clap_parses_patch_with_negative_flags() {
        let cli = Cli::try_parse_from([
            "x1t-cli",
            "fps",
            "patch",
            "clip.mp4",
            "--strategy",
            "zilem-mobile",
            "--preset",
            "60",
            "--no-fix-codec",
            "--no-normalize-audio",
            "--json",
        ])
        .expect("parse");
        match cli.command {
            TopCommand::Fps {
                command: FpsCommand::Patch(p),
            } => {
                assert!(p.no_fix_codec);
                assert!(p.no_normalize_audio);
                assert!(p.json);
                assert_eq!(p.strategy.as_deref(), Some("zilem-mobile"));
            }
            _ => panic!("unexpected variant"),
        }
    }

    #[test]
    fn clap_parses_checker_and_download() {
        let cli = Cli::try_parse_from([
            "x1t-cli",
            "checker",
            "https://www.tiktok.com/@a/video/123",
            "--json",
            "--include-urls",
            "--timeout",
            "15",
            "--retries",
            "2",
        ])
        .expect("checker parse");
        assert!(matches!(cli.command, TopCommand::Checker(_)));

        let dl = Cli::try_parse_from([
            "x1t-cli",
            "download",
            "https://example.com/v.mp4",
            "out.mp4",
        ])
        .expect("download parse");
        assert!(matches!(dl.command, TopCommand::Download { .. }));

        let bt = Cli::try_parse_from([
            "x1t-cli",
            "best-times",
            "@creator",
            "--limit",
            "12",
            "--json",
        ])
        .expect("best-times parse");
        assert!(matches!(bt.command, TopCommand::BestTimes(_)));
    }

    #[test]
    fn download_non_https_returns_usage_exit_2() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt");
        let code = rt.block_on(run_download("http://example.com/v.mp4", "out.mp4"));
        assert_eq!(code, 2);
    }

    #[test]
    fn check_supported_rejects_unknown_ext() {
        assert!(check_supported(Path::new("clip.mp4")).is_ok());
        assert!(check_supported(Path::new("clip.MOV")).is_ok());
        assert!(check_supported(Path::new("clip.mkv")).is_ok());
        let err = check_supported(Path::new("clip.avi")).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }
}

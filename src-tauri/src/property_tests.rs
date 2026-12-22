use crate::batch_queue::{parse_nvidia_smi_csv, BatchQueueCore, JobStatus, TempTracker};
use crate::subtitles::{build_burn_subtitles_filter, escape_ffmpeg_subtitle_path};
use crate::updates::is_newer;
use crate::workflow::is_watch_video;
use proptest::prelude::*;
use std::path::Path;

#[derive(Debug, Clone)]
enum QueueAction {
    Enqueue(String),
    NextPending,
    Complete(usize),
    Fail(usize),
    Cancel(usize),
    Retry(usize),
    ClearDone,
    SetPaused(bool),
}

fn queue_action_strategy() -> impl Strategy<Value = QueueAction> {
    prop_oneof![
        "[a-zA-Z0-9_ .-]{0,16}".prop_map(QueueAction::Enqueue),
        Just(QueueAction::NextPending),
        (0usize..12).prop_map(QueueAction::Complete),
        (0usize..12).prop_map(QueueAction::Fail),
        (0usize..12).prop_map(QueueAction::Cancel),
        (0usize..12).prop_map(QueueAction::Retry),
        Just(QueueAction::ClearDone),
        any::<bool>().prop_map(QueueAction::SetPaused),
    ]
}

fn is_escaped_at(s: &str, byte_idx: usize) -> bool {
    let bytes = s.as_bytes();
    let mut backslashes = 0usize;
    let mut i = byte_idx;
    while i > 0 && bytes[i - 1] == b'\\' {
        backslashes += 1;
        i -= 1;
    }
    backslashes % 2 == 1
}

proptest! {
    #[test]
    fn prop_batch_queue_state_machine_invariants(
        actions in prop::collection::vec(queue_action_strategy(), 1..=60),
    ) {
        let mut q = BatchQueueCore::default();

        for action in actions {
            match action {
                QueueAction::Enqueue(raw) => {
                    let prev_len = q.jobs.len();
                    let added = q.enqueue(vec![raw.clone()]);
                    if raw.trim().is_empty() {
                        prop_assert!(added.is_empty());
                        prop_assert_eq!(q.jobs.len(), prev_len);
                    } else {
                        prop_assert_eq!(added.len(), 1);
                        let expected_status = if q.paused { JobStatus::Paused } else { JobStatus::Pending };
                        prop_assert_eq!(added[0].status, expected_status);
                    }
                }
                QueueAction::NextPending => {
                    let was_paused = q.paused;
                    let had_running = q.jobs.iter().any(|j| j.status == JobStatus::Running);
                    let first_pending = q.jobs.iter().find(|j| j.status == JobStatus::Pending).map(|j| j.id.clone());
                    let picked = q.next_pending_id();
                    if was_paused || had_running {
                        prop_assert!(picked.is_none());
                    } else {
                        prop_assert_eq!(picked, first_pending);
                    }
                }
                QueueAction::Complete(idx) => {
                    if let Some(id) = q.jobs.get(idx).map(|j| j.id.clone()) {
                        q.complete(&id, Some("out.mp4".into()));
                        let job = q.get_job(&id).unwrap();
                        prop_assert_eq!(job.status, JobStatus::Done);
                        prop_assert_eq!(job.progress, 100.0);
                    }
                }
                QueueAction::Fail(idx) => {
                    if let Some(id) = q.jobs.get(idx).map(|j| j.id.clone()) {
                        q.fail(&id, "boom".into());
                        prop_assert_eq!(q.get_job(&id).unwrap().status, JobStatus::Failed);
                    }
                }
                QueueAction::Cancel(idx) => {
                    if let Some(job_before) = q.jobs.get(idx).cloned() {
                        let prev = q.cancel(&job_before.id);
                        prop_assert_eq!(prev, Some(job_before.status));
                        let job_after = q.get_job(&job_before.id).unwrap();
                        if job_before.status == JobStatus::Done {
                            prop_assert_eq!(job_after.status, JobStatus::Done);
                        } else {
                            prop_assert_eq!(job_after.status, JobStatus::Failed);
                        }
                    }
                }
                QueueAction::Retry(idx) => {
                    if let Some(job_before) = q.jobs.get(idx).cloned() {
                        let res = q.retry(&job_before.id);
                        if job_before.status == JobStatus::Failed {
                            let retried = res.expect("failed job must retry");
                            prop_assert_eq!(retried.retries, job_before.retries.saturating_add(1));
                            let expected = if q.paused { JobStatus::Paused } else { JobStatus::Pending };
                            prop_assert_eq!(retried.status, expected);
                        } else {
                            prop_assert!(res.is_err());
                        }
                    }
                }
                QueueAction::ClearDone => {
                    let done_before = q.jobs.iter().filter(|j| j.status == JobStatus::Done).count();
                    let removed = q.clear_done();
                    prop_assert_eq!(removed, done_before);
                    prop_assert!(q.jobs.iter().all(|j| j.status != JobStatus::Done));
                }
                QueueAction::SetPaused(p) => {
                    q.paused = p;
                }
            }

            // Global invariant: at most 1 Running job at any point.
            let running_count = q.jobs.iter().filter(|j| j.status == JobStatus::Running).count();
            prop_assert!(running_count <= 1, "running_count={running_count}");
        }
    }

    #[test]
    fn prop_subtitle_escape_and_filter_safe_on_thai_and_special_chars(
        seg1 in "[ก-๙a-zA-Z0-9 _'\\[\\],;:]{1,20}",
        seg2 in "[ก-๙a-zA-Z0-9 _'\\[\\],;:]{1,20}",
        font in "[ก-๙a-zA-Z0-9 _'\\[\\],;:\\\\]{0,24}",
    ) {
        let raw_path = format!(r"C:\{seg1}\{seg2}.srt");
        let escaped = escape_ffmpeg_subtitle_path(Path::new(&raw_path));
        for (idx, ch) in escaped.char_indices() {
            if matches!(ch, ':' | '\'' | '[' | ']' | ',' | ';') {
                prop_assert!(is_escaped_at(&escaped, idx), "unescaped {ch:?} at {idx} in {escaped:?}");
            }
        }

        let filter = build_burn_subtitles_filter(Path::new(&raw_path), Some(&font), None);
        if let Some(pos) = filter.find(":force_style='FontName=") {
            let val_start = pos + ":force_style='FontName=".len();
            let val = filter[val_start..].strip_suffix('\'').expect("closing quote");
            for ch in ['\'', ':', ',', ';', '[', ']', '\\'] {
                prop_assert!(!val.contains(ch), "unsafe char {ch:?} in font value {val:?}");
            }
        }
    }

    #[test]
    fn prop_watch_filter_rejects_all_generated_suffixes(
        stem in "[a-zA-Z0-9_ -]{1,24}",
        ext_idx in 0usize..4,
        suf_idx in 0usize..11,
    ) {
        let exts = ["mp4", "mov", "mkv", "webm"];
        let suffixes = [
            "_lufs", "_trim", "_9x16", "_blur", "_x1tblur", "_x1t", "_patched", "_part",
            "_reframe", "_sub", "_smooth",
        ];
        let ext = exts[ext_idx];
        let suf = suffixes[suf_idx];

        let generated = format!(r"C:\watch\{stem}{suf}.{ext}");
        prop_assert!(!is_watch_video(Path::new(&generated)));

        let prefixed = format!(r"C:\watch\x1t_{stem}.{ext}");
        prop_assert!(!is_watch_video(Path::new(&prefixed)));

        let tmp = format!(r"C:\watch\{stem}.{ext}.tmp");
        let part = format!(r"C:\watch\{stem}.{ext}.part");
        prop_assert!(!is_watch_video(Path::new(&tmp)));
        prop_assert!(!is_watch_video(Path::new(&part)));
    }

    #[test]
    fn prop_semver_strict_weak_ordering(
        a in (0u16..5, 0u16..5, 0u16..5),
        b in (0u16..5, 0u16..5, 0u16..5),
        c in (0u16..5, 0u16..5, 0u16..5),
    ) {
        let sa = format!("v{}.{}.{}", a.0, a.1, a.2);
        let sb = format!("{}.{}.{}", b.0, b.1, b.2);
        let sc = format!("v{}.{}.{}-beta.1", c.0, c.1, c.2);

        prop_assert!(!is_newer(&sa, &sa));
        if is_newer(&sa, &sb) {
            prop_assert!(!is_newer(&sb, &sa));
        }
        if is_newer(&sa, &sb) && is_newer(&sb, &sc) {
            prop_assert!(is_newer(&sa, &sc));
        }
    }

    #[test]
    fn prop_parse_nvidia_smi_csv_roundtrip_and_fuzz(
        raw in "\\PC{0,100}",
        util in 0u32..=100,
        used in 0u64..=65536,
        total in 1u64..=65536,
    ) {
        let _ = parse_nvidia_smi_csv(&raw);
        let valid = format!("{util}, {used}, {total}\n");
        let stats = parse_nvidia_smi_csv(&valid).expect("valid nvidia-smi row");
        prop_assert!(stats.available);
        prop_assert_eq!(stats.gpu_util, Some(util as f32));
        prop_assert_eq!(stats.vram_used_mb, Some(used));
        prop_assert_eq!(stats.vram_total_mb, Some(total));
    }
}

#[test]
fn prop_temp_tracker_never_forgets_unremovable_paths() {
    let dir = std::env::temp_dir().join(format!("x1t-tt-prop-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = dir.join("manifest.json");
    let removable = dir.join("temp_ok.tmp");
    std::fs::write(&removable, b"temp").unwrap();

    // A non-empty directory removed via remove_file? No, TempTracker calls remove_dir_all for dirs.
    // Simulate a locked/unremovable file by opening it without FILE_SHARE_DELETE on Windows,
    // or verify cleanup keeps skipped entries on failure.
    let locked_path = dir.join("locked.tmp");
    std::fs::write(&locked_path, b"locked").unwrap();

    let mut tracker = TempTracker::load(manifest.clone());
    tracker.register("job1", removable.clone());
    tracker.register("job1", locked_path.clone());

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open with share_mode = 0 so Windows rejects deletion.
        let _guard = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked_path)
            .unwrap();
        let report = tracker.cleanup_job("job1");
        assert_eq!(report.removed, 1);
        assert_eq!(report.skipped, vec![locked_path.clone()]);
        assert!(!removable.exists());

        // Reload manifest from disk: locked_path must still be tracked for retry on next startup!
        let reloaded = TempTracker::load(manifest.clone());
        drop(_guard);
        let mut retry = reloaded;
        let retry_report = retry.cleanup_job("job1");
        assert_eq!(retry_report.removed, 1);
        assert!(retry_report.skipped.is_empty());
        assert!(!locked_path.exists());
    }

    #[cfg(not(windows))]
    {
        let report = tracker.cleanup_job("job1");
        assert_eq!(report.removed, 2);
        assert!(report.skipped.is_empty());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

pub mod checker_types;
pub mod countries;
pub mod error;
pub mod fps_types;
pub mod history;
pub mod settings;
pub mod ud_types;
pub mod win_job;

pub use error::{Result, X1tError};
pub use settings::FpsSettings;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn error_exit_codes_match_python() {
        assert_eq!(X1tError::Usage("bad".into()).exit_code(), 2);
        assert_eq!(X1tError::FileOrPatch("fail".into()).exit_code(), 1);
        assert_eq!(X1tError::Blocked("waf".into()).exit_code(), 3);
        assert_eq!(X1tError::Unavailable("gone".into()).exit_code(), 4);
        assert_eq!(X1tError::Parse("json".into()).exit_code(), 5);
        assert_eq!(X1tError::Cancelled.exit_code(), 130);
    }

    #[test]
    fn settings_load_save_and_patch() {
        let dir = std::env::temp_dir().join(format!("x1t_core_test_{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");

        let mut s = FpsSettings::default();
        assert_eq!(s.strategy, "x1t-haze");
        assert_eq!(s.bitrate_target_mbps, 16);

        let mut patch = serde_json::Map::new();
        patch.insert("strategy".into(), json!("bxd-clean"));
        patch.insert("bitrate_target_mbps".into(), json!(99));
        patch.insert("unknown_ignored".into(), json!(123));
        s.apply_json_patch(&patch).expect("apply patch");
        assert_eq!(s.strategy, "bxd-clean");
        assert_eq!(s.bitrate_target_mbps, 24); // clamped to max

        s.save(Some(&path)).expect("save");
        let loaded = FpsSettings::load(Some(&path));
        assert_eq!(loaded.strategy, "bxd-clean");
        assert_eq!(loaded.bitrate_target_mbps, 24);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_round_trip_and_source_replace() {
        let dir = std::env::temp_dir().join(format!("x1t_hist_test_{}", uuid::Uuid::new_v4()));
        let hist = dir.join("job_history.json");
        let staged = PathBuf::from(r"C:\tmp\staged\clip.mp4");
        let orig = PathBuf::from(r"C:\videos\clip.mp4");
        let out = PathBuf::from(r"C:\videos\clip_X1T.mp4");

        let rec = history::record_job(
            &staged,
            &out,
            None,
            60000,
            "x1t-haze",
            "tiktok",
            Some(&hist),
        )
        .expect("record");
        assert!(!rec.rolled_back);

        history::replace_history_source(&staged, &orig, Some(&hist));
        let loaded = history::load_history(Some(&hist), 10);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].src, r"C:\videos\clip.mp4");

        let updated = history::mark_rolled_back(&rec.job_id, Some(&hist)).expect("rollback");
        assert!(updated.rolled_back);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn countries_lookup_matches_pycountry() {
        let (code, name, flag) = countries::resolve_region(Some("th"));
        assert_eq!(code, "TH");
        assert_eq!(name, "Thailand");
        assert_eq!(flag, "🇹🇭");
    }
}

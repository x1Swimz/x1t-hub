pub mod batch_queue;
pub mod blur_tools;
pub mod clip_fix;
pub mod commands;
pub mod compress_tools;
pub mod fps_tools;
pub mod overlay_profiles;
pub mod platform;
pub mod smooth_tools;
pub mod subtitles;
pub mod ud;
pub mod updates;
pub mod video_tools;
pub mod workflow;

#[cfg(test)]
mod property_tests;

use fps_tools::{CliAction, WatcherManager};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, RunEvent};
use ud::{AppState, Runtime};

pub fn handle_cli_args(app: &AppHandle, argv: &[String], cwd: &str) {
    match fps_tools::parse_cli_action(argv, cwd) {
        CliAction::QuickPatch(target) => {
            let handle = app.clone();
            std::thread::spawn(move || {
                let _ = fps_tools::run_quick_patch_in_app(&handle, &target);
            });
        }
        CliAction::FocusMain => {
            platform::show_main(app);
        }
        CliAction::Ignore => {}
    }
}

pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            handle_cli_args(app, &argv, &cwd);
        }))
        .plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let args: Vec<String> = std::env::args().collect();
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let CliAction::QuickPatch(target) = fps_tools::parse_cli_action(&args, &cwd) {
                std::process::exit(fps_tools::run_quick_patch_cli(&target));
            }
            let token = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            app.manage(AppState {
                token,
                runtime: Mutex::new(Runtime {
                    port: None,
                    server: None,
                    quitting: false,
                }),
            });
            app.manage(WatcherManager::default());
            app.manage(blur_tools::BlurJobManager::default());
            let queue_mgr = batch_queue::BatchQueueManager::new();
            queue_mgr.cleanup_startup_orphans();
            app.manage(queue_mgr);
            app.manage(workflow::WorkflowWatcherManager::default());
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let _ = ud::start_backend(&handle, &handle.state::<AppState>());
            });
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                let watch_handle = app.handle().clone();
                std::thread::spawn(move || {
                    let settings = fps_tools::load_fps_settings();
                    if settings.watch_folder_enabled && !settings.watch_folder.trim().is_empty() {
                        if !settings.watch_workflow_preset.trim().is_empty() {
                            let _ = watch_handle
                                .state::<workflow::WorkflowWatcherManager>()
                                .sync(
                                    &watch_handle,
                                    true,
                                    &settings.watch_folder,
                                    &settings.watch_workflow_preset,
                                );
                        } else {
                            let _ = watch_handle.state::<WatcherManager>().sync(
                                &watch_handle,
                                true,
                                &settings.watch_folder,
                            );
                        }
                    }
                    if settings.explorer_menu {
                        let _ = fps_tools::set_explorer_menu(true);
                    }
                });
                let tray_ready = platform::setup(app.handle())?;
                platform::apply_window_prefs(app.handle());
                if !tray_ready || !platform::is_minimized_launch() {
                    platform::show_main(app.handle());
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ud_bridge,
            commands::checker_inspect,
            commands::checker_download,
            commands::checker_best_times,
            commands::fps_patch,
            commands::fps_probe,
            commands::fps_history,
            commands::fps_undo,
            commands::fps_get_settings,
            commands::fps_set_settings,
            commands::check_app_update,
            commands::open_update_page,
            updates::check_for_update,
            updates::download_and_install_update,
            commands::read_clipboard_text,
            commands::fps_watcher_sync,
            commands::fps_watcher_status,
            commands::fps_explorer_menu_status,
            commands::fps_explorer_menu_set,
            commands::open_tiktok_studio,
            commands::overlay_start,
            commands::overlay_running,
            commands::overlay_stop,
            commands::overlay_get_config,
            commands::overlay_save_config,
            commands::blur_detect_runtime,
            commands::blur_list_gpus,
            commands::blur_get_settings,
            commands::blur_set_settings,
            commands::blur_render,
            commands::blur_cancel,
            commands::blur_install_backend,
            commands::blur_cancel_install,
            commands::blur_runtime_status,
            commands::blur_install_runtime,
            commands::blur_install_gpu_pack,
            commands::blur_cancel_runtime_install,
            commands::smooth_probe_video,
            commands::smooth_get_settings,
            commands::smooth_set_settings,
            commands::smooth_render,
            commands::smooth_cancel,
            commands::smooth_pick_onnx_model,
            commands::smooth_import_local_model,
            commands::smooth_install_model,
            commands::enqueue_jobs,
            commands::enqueue_tool_jobs,
            commands::cancel_job,
            commands::retry_job,
            commands::clear_done,
            commands::get_batch_queue,
            commands::get_gpu_stats,
            commands::workflow_watcher_set,
            commands::workflow_watcher_status,
            commands::extract_compare_frames,
            commands::check_whisper_status,
            commands::pick_whisper_model,
            commands::read_srt_file,
            commands::save_srt_file,
            commands::burn_srt_into_video,
            commands::preview_compress_plan,
            commands::enqueue_target_compress,
            commands::copy_file_to_clipboard,
            commands::probe_compress_files,
            commands::get_hardware_diagnostics,
            commands::refresh_hardware_diagnostics,
            commands::get_diagnostics_markdown,
            commands::get_clip_fix_settings,
            commands::set_clip_fix_settings,
            commands::pick_gifski_binary,
            commands::probe_clip_fix_media,
            commands::generate_hdr_preview_pair,
            commands::generate_layout_preview_frame,
            commands::enqueue_hdr_to_sdr,
            commands::enqueue_vertical_layout,
            commands::enqueue_loop_export,
            overlay_profiles::overlay_list_profiles,
            overlay_profiles::overlay_switch_profile,
            overlay_profiles::overlay_create_profile,
            overlay_profiles::overlay_duplicate_profile,
            overlay_profiles::overlay_rename_profile,
            overlay_profiles::overlay_delete_profile,
            commands::pick_videos,
            commands::pick_folder,
            commands::pick_cookies_file,
            commands::save_video_dialog,
            commands::reveal_file,
            commands::reveal_file_in_explorer,
            commands::drag_file_out,
            platform::get_app_prefs,
            platform::set_close_to_tray,
            platform::set_start_with_windows,
            platform::set_always_on_top,
            platform::set_start_minimized,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                platform::handle_close(window, api);
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to build x1t-hub")
        .run(|app, event| {
            if matches!(event, RunEvent::Exit | RunEvent::ExitRequested { .. }) {
                ud::shutdown(app);
            }
        });
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use x1t_hub::fps_tools;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--quick-patch")
        && fps_tools::parse_quick_patch_arg(&args).is_none()
    {
        eprintln!("usage: x1t-hub --quick-patch <video>");
        std::process::exit(2);
    }

    x1t_hub::run();
}

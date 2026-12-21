// Prevents additional console window on Windows in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().any(|a| a == "--claude-hook") {
        tokenbar_lib::run_claude_hook_cli();
        return;
    }
    if std::env::args_os().any(|a| a == "--uninstall-claude-hook") {
        tokenbar_lib::run_uninstall_claude_hook_cli();
        return;
    }
    tokenbar_lib::run();
}

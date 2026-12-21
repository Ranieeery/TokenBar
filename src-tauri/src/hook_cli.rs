use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn resolve_data_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = env::var("TOKENBAR_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("TokenBar"))
}

fn write_statusline_atomic(data_dir: &Path, bytes: &[u8]) {
    if fs::create_dir_all(data_dir).is_err() {
        return;
    }

    let target = data_dir.join("claude-statusline.json");
    let tmp = data_dir.join(format!("claude-statusline.json.tmp.{}", std::process::id()));

    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::write(&target, bytes);
            let _ = fs::remove_file(&tmp);
        }
    } else {
        let _ = fs::write(&target, bytes);
    }
}

fn find_bash() -> PathBuf {
    let git_bash_candidates = [
        r"C:\Program Files\Git\bin\bash.exe",
        r"C:\Program Files\Git\usr\bin\bash.exe",
        r"C:\Program Files (x86)\Git\bin\bash.exe",
    ];

    for path in git_bash_candidates {
        let p = PathBuf::from(path);
        if p.is_file() {
            return p;
        }
    }

    if let Ok(path_var) = env::var("PATH") {
        let mut fallback: Option<PathBuf> = None;
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("bash.exe");
            if candidate.is_file() {
                let lower = candidate.to_string_lossy().to_ascii_lowercase();
                if !lower.contains("windowsapps") {
                    return candidate;
                }
                if fallback.is_none() {
                    fallback = Some(candidate);
                }
            }
        }
        if let Some(p) = fallback {
            return p;
        }
    }

    PathBuf::from("bash")
}

fn run_chained_command(data_dir: &Path, stdin_bytes: &[u8]) {
    let chain_file = data_dir.join("claude-chained-command.txt");
    let Ok(raw_cmd) = fs::read_to_string(&chain_file) else {
        return;
    };
    let cmd = raw_cmd.trim();
    if cmd.is_empty() {
        return;
    }

    let bash = find_bash();
    let mut child_cmd = Command::new(bash);
    child_cmd
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    #[cfg(windows)]
    child_cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(mut child) = child_cmd.spawn() else {
        return;
    };

    if let Some(mut child_stdin) = child.stdin.take() {
        let _ = child_stdin.write_all(stdin_bytes);
        let _ = child_stdin.flush();
    }

    let _ = child.wait();
}

pub fn run_claude_hook_cli() {
    let mut buf = Vec::new();
    if io::stdin().read_to_end(&mut buf).is_err() {
        return;
    }

    let Some(data_dir) = resolve_data_dir() else {
        return;
    };

    write_statusline_atomic(&data_dir, &buf);
    run_chained_command(&data_dir, &buf);
}

/// `--uninstall-claude-hook`: run by the uninstaller, before tokenbar.exe is deleted.
pub fn run_uninstall_claude_hook_cli() {
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let _ = crate::providers::claude::disconnect_for_uninstall(
        &crate::config::resolve_claude_dir(),
        &crate::config::resolve_data_dir(),
        &exe,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn statusline_write_replaces_the_previous_reading() {
        let tmp = tempdir().unwrap();
        let data_dir = tmp.path().join("new-folder");
        write_statusline_atomic(&data_dir, b"first, longer reading");
        write_statusline_atomic(&data_dir, b"second");
        assert_eq!(fs::read(data_dir.join("claude-statusline.json")).unwrap(), b"second");
        assert_eq!(fs::read_dir(&data_dir).unwrap().count(), 1, "temp file left behind");
    }

    #[test]
    fn chained_command_receives_the_same_stdin() {
        let tmp = tempdir().unwrap();
        // No chained command: nothing to run
        run_chained_command(tmp.path(), b"ignored");

        let out = tmp.path().join("out.txt");
        let cmd = format!("cat > '{}'", out.to_string_lossy().replace('\\', "/"));
        fs::write(tmp.path().join("claude-chained-command.txt"), cmd).unwrap();
        run_chained_command(tmp.path(), br#"{"model":"x"}"#);
        assert_eq!(fs::read(&out).unwrap(), br#"{"model":"x"}"#);
    }
}

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs a system tool and returns what it wrote, or the first line of its error.
/// `input` goes through stdin, where other users cannot see it.
pub fn run(program: &str, args: &[&str], input: Option<&str>) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8") // we read the output
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| tiriva_kit::io_error(&e))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(format!("{text}\n").as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| tiriva_kit::io_error(&e))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let errors = String::from_utf8_lossy(&out.stderr);
    let line = errors
        .lines()
        .find(|l| l.starts_with("Error"))
        .or(errors.lines().next())
        .unwrap_or(program);
    Err(line.trim_start_matches("Error: ").to_string())
}

pub fn exists(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

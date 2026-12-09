use serde_json::{Value, json};
use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

type OpenApp = dyn Fn(&str, &str) -> io::Result<()> + Send + Sync;
struct Attempt {
    at: Instant,
    failed: bool,
}

#[derive(Clone)]
pub struct ViewerLauncher {
    base_url: String,
    open: Arc<OpenApp>,
    last_attempt: Arc<Mutex<Option<Attempt>>>,
}

impl ViewerLauncher {
    pub fn new(
        base_url: String,
        open: impl Fn(&str, &str) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            base_url,
            open: Arc::new(open),
            last_attempt: Arc::new(Mutex::new(None)),
        }
    }
    pub fn connected(&self) {
        *self.last_attempt.lock().unwrap() = None;
    }

    pub async fn open_if_needed(&self, workspace: &str) -> Value {
        {
            let mut last = self.last_attempt.lock().unwrap();
            if let Some(attempt) = last
                .as_ref()
                .filter(|a| a.at.elapsed() < Duration::from_secs(10))
            {
                return opening(if attempt.failed { "failed" } else { "pending" });
            }
            *last = Some(Attempt {
                at: Instant::now(),
                failed: false,
            });
        }
        let open = self.open.clone();
        let url = self.base_url.clone();
        let workspace = workspace.to_string();
        let succeeded = tokio::task::spawn_blocking(move || open(&url, &workspace))
            .await
            .is_ok_and(|result| result.is_ok());
        if !succeeded && let Some(attempt) = self.last_attempt.lock().unwrap().as_mut() {
            attempt.failed = true;
        }
        opening(if succeeded { "requested" } else { "failed" })
    }
}

fn opening(status: &str) -> Value {
    json!({"status":status,"error":if status=="failed" {Some("Could not launch the desktop app. Check the companion's desktop session and Electron installation, or run atw open.")}else{None}})
}

pub fn launch_desktop(
    directory: &std::path::Path,
    url: &str,
    workspace: Option<&str>,
    background: bool,
) -> io::Result<()> {
    let (mut child, _) = spawn_desktop(directory, url, workspace, background)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Starts the desktop app and reports it as failed when it exits unsuccessfully
/// within a few seconds, with what it wrote to the desktop log.
pub fn open_desktop(directory: &std::path::Path, url: &str) -> anyhow::Result<()> {
    let (child, log) = spawn_desktop(directory, url, None, false)?;
    wait_for_early_failure(child, &log, Duration::from_secs(3))
}

/// Where the desktop app's output goes, so a failed launch can be diagnosed.
pub struct DesktopLog {
    pub path: std::path::PathBuf,
    pub start: u64,
}

fn spawn_desktop(
    directory: &std::path::Path,
    url: &str,
    workspace: Option<&str>,
    background: bool,
) -> io::Result<(std::process::Child, DesktopLog)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut command = std::process::Command::new(root.join("node_modules/electron/dist/electron"));
    command
        .arg(root.join("desktop/main.cjs"))
        .arg("--data-dir")
        .arg(directory)
        .arg("--url")
        .arg(url)
        .env_remove("ELECTRON_RUN_AS_NODE");
    if let Some(workspace) = workspace {
        command.arg("--workspace").arg(workspace);
    }
    if background {
        command.arg("--background");
    }
    spawn_logged(command, &directory.join("desktop.log"))
}

pub fn spawn_logged(
    mut command: std::process::Command,
    log: &std::path::Path,
) -> io::Result<(std::process::Child, DesktopLog)> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Append, so a launch that only raises a running app keeps that app's output.
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    let start = file.metadata()?.len();
    let child = command
        .stdin(std::process::Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file)
        .spawn()?;
    Ok((
        child,
        DesktopLog {
            path: log.to_path_buf(),
            start,
        },
    ))
}

pub fn wait_for_early_failure(
    mut child: std::process::Child,
    log: &DesktopLog,
    within: Duration,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let output = std::fs::read(&log.path).unwrap_or_default();
            let output =
                String::from_utf8_lossy(output.get(log.start as usize..).unwrap_or_default());
            anyhow::bail!(
                "The desktop app exited ({status}). Its output, also in {}:\n{}",
                log.path.display(),
                output.trim_end()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> std::process::Command {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(script);
        command
    }

    #[test]
    fn an_early_failure_reports_the_apps_output() {
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("desktop.log");
        std::fs::write(&log, "earlier launch\n").unwrap();
        let (child, log) =
            spawn_logged(sh("echo sandbox misconfigured >&2; exit 133"), &log).unwrap();
        let error = wait_for_early_failure(child, &log, Duration::from_secs(5))
            .unwrap_err()
            .to_string();
        assert!(error.contains("sandbox misconfigured"), "{error}");
        assert!(!error.contains("earlier launch"), "{error}");
    }

    #[test]
    fn a_running_or_handed_off_app_is_a_success() {
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("desktop.log");
        let (child, log_info) = spawn_logged(sh("exit 0"), &log).unwrap();
        wait_for_early_failure(child, &log_info, Duration::from_secs(5)).unwrap();
        let (child, log_info) = spawn_logged(sh("sleep 5"), &log).unwrap();
        wait_for_early_failure(child, &log_info, Duration::from_millis(200)).unwrap();
    }
}

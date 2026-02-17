use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use tokio::sync::Semaphore;
use tokio::sync::mpsc;

use crate::{FtpConfig, HostResult, ftp};

const DEFAULT_CONCURRENCY: usize = 200;
const DEFAULT_SCAN_RANGE: &str = "0.0.0.0/0";

/// Default excludes: broadcast, loopback, link-local, and RFC1918 private ranges.
const DEFAULT_EXCLUDES: &[&str] = &[
    "255.255.255.255",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
];

#[derive(Clone)]
pub struct ScanConfig {
    pub rate: u32,
    pub port: u16,
    pub limit: Option<usize>,
    pub depth: u32,
    pub concurrency: usize,
    pub probe_timeout_secs: Option<u64>,
    pub excludes: Vec<String>,
    pub scan_range: String,
    pub ftp: FtpConfig,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            rate: 10_000,
            port: 21,
            limit: None,
            depth: 0,
            concurrency: DEFAULT_CONCURRENCY,
            probe_timeout_secs: None,
            excludes: DEFAULT_EXCLUDES.iter().map(|&s| s.to_string()).collect(),
            scan_range: DEFAULT_SCAN_RANGE.to_string(),
            ftp: FtpConfig::default(),
        }
    }
}

/// Event sent from the scan pipeline.
#[derive(Debug, Clone)]
pub enum ScanEvent {
    /// A new IP was discovered by masscan.
    Discovered(String),
    /// FTP probe completed for a host.
    Probed {
        result: HostResult,
        duration_ms: u64,
    },
    /// FTP probe failed for a host.
    ProbeFailed {
        ip: String,
        error: String,
        duration_ms: u64,
        timed_out: bool,
    },
    /// Scan-level error (e.g., masscan needs root).
    Error(String),
    /// Scan finished.
    Done,
}

fn masscan_command(config: &ScanConfig) -> Command {
    let mut cmd = Command::new("masscan");
    cmd.args([
        &config.scan_range,
        "-p",
        &config.port.to_string(),
        "--rate",
        &config.rate.to_string(),
        "-oL",
        "-",
    ]);

    for exclude in &config.excludes {
        cmd.args(["--exclude", exclude]);
    }

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

fn spawn_probe(
    ip: String,
    depth: u32,
    ftp_config: &FtpConfig,
    probe_timeout_secs: Option<u64>,
    semaphore: &std::sync::Arc<Semaphore>,
    tx: &mpsc::UnboundedSender<ScanEvent>,
) -> tokio::task::JoinHandle<()> {
    let tx = tx.clone();
    let sem = semaphore.clone();
    let ftp_cfg = ftp_config.clone();

    tokio::spawn(async move {
        let Ok(_permit) = sem.acquire().await else {
            return;
        };
        let timeout_ms = ftp_cfg.timeout_secs.saturating_mul(1000);
        let start = std::time::Instant::now();

        let result = if let Some(pt) = probe_timeout_secs {
            tokio::time::timeout(
                std::time::Duration::from_secs(pt),
                ftp::tree_host_async(ip.clone(), depth, &ftp_cfg),
            )
            .await
        } else {
            Ok(ftp::tree_host_async(ip.clone(), depth, &ftp_cfg).await)
        };

        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        match result {
            Ok(Ok(files)) => {
                let _ = tx.send(ScanEvent::Probed {
                    result: HostResult { ip, files },
                    duration_ms,
                });
            }
            Ok(Err(e)) => {
                let _ = tx.send(ScanEvent::ProbeFailed {
                    ip,
                    error: e.to_string(),
                    duration_ms,
                    timed_out: duration_ms >= timeout_ms,
                });
            }
            Err(_) => {
                let _ = tx.send(ScanEvent::ProbeFailed {
                    ip,
                    error: "probe timeout".to_string(),
                    duration_ms,
                    timed_out: true,
                });
            }
        }
    })
}

/// Run a live scan where IPs stream in and probes start immediately.
///
/// Uses a channel so the TUI can update in real-time. Returns the task
/// handle and the masscan child PID (for cleanup on quit).
///
/// # Errors
/// Returns an error if masscan fails to start.
pub fn run_scan_live(
    config: ScanConfig,
    tx: mpsc::UnboundedSender<ScanEvent>,
) -> Result<(tokio::task::JoinHandle<()>, u32), Box<dyn std::error::Error + Send + Sync>> {
    let mut child = masscan_command(&config).spawn()?;
    let pid = child.id();

    // stdout was configured as piped above, so this is always Some
    let Some(stdout) = child.stdout.take() else {
        unreachable!("stdout was configured as piped");
    };
    let limit = config.limit;
    let depth = config.depth;
    let concurrency = config.concurrency;
    let probe_timeout_secs = config.probe_timeout_secs;
    let ftp_config = config.ftp;

    let stderr = child.stderr.take();

    let handle = tokio::spawn(async move {
        let reader = BufReader::new(stdout);
        let semaphore = std::sync::Arc::new(Semaphore::new(concurrency));
        let mut count: usize = 0;
        let mut probe_handles = Vec::new();

        for line in reader.lines() {
            let Ok(line) = line else { continue };
            let Some(ip) = parse_masscan_line(&line) else {
                continue;
            };

            if let Some(limit) = limit
                && count >= limit
            {
                break;
            }
            count += 1;

            let _ = tx.send(ScanEvent::Discovered(ip.clone()));

            probe_handles.push(spawn_probe(
                ip,
                depth,
                &ftp_config,
                probe_timeout_secs,
                &semaphore,
                &tx,
            ));
        }

        // Check if masscan exited with an error
        if count == 0
            && let Some(stderr) = stderr
        {
            let mut err_output = String::new();
            let mut err_reader = BufReader::new(stderr);
            let _ = std::io::Read::read_to_string(&mut err_reader, &mut err_output);
            let err_msg = err_output.trim().to_string();
            if err_msg.is_empty() {
                let _ = tx.send(ScanEvent::Error(
                    "masscan produced no output (may need root)".to_string(),
                ));
            } else {
                let _ = tx.send(ScanEvent::Error(err_msg));
            }
        }

        for handle in probe_handles {
            let _ = handle.await;
        }

        let _ = tx.send(ScanEvent::Done);
        let _ = child.kill();
    });

    Ok((handle, pid))
}

pub(crate) fn parse_masscan_line(line: &str) -> Option<String> {
    // masscan -oL format: "open tcp 21 <ip> <timestamp>"
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() >= 4 && parts[0] == "open" {
        Some(parts[3].to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_masscan_line_valid() {
        let line = "open tcp 21 192.168.1.1 1707900000";
        assert_eq!(parse_masscan_line(line), Some("192.168.1.1".to_string()));
    }

    #[test]
    fn parse_masscan_line_different_port() {
        let line = "open tcp 22 10.0.0.5 1707900000";
        assert_eq!(parse_masscan_line(line), Some("10.0.0.5".to_string()));
    }

    #[test]
    fn parse_masscan_line_comment() {
        let line = "#masscan";
        assert_eq!(parse_masscan_line(line), None);
    }

    #[test]
    fn parse_masscan_line_empty() {
        assert_eq!(parse_masscan_line(""), None);
    }

    #[test]
    fn parse_masscan_line_end_marker() {
        let line = "# end";
        assert_eq!(parse_masscan_line(line), None);
    }

    #[test]
    fn parse_masscan_line_closed() {
        let line = "closed tcp 21 192.168.1.1 1707900000";
        assert_eq!(parse_masscan_line(line), None);
    }

    #[test]
    fn parse_masscan_line_extra_fields() {
        let line = "open tcp 21 172.16.0.1 1707900000 extra_field";
        assert_eq!(parse_masscan_line(line), Some("172.16.0.1".to_string()));
    }

    #[test]
    fn parse_masscan_line_ipv6() {
        let line = "open tcp 21 ::1 1707900000";
        assert_eq!(parse_masscan_line(line), Some("::1".to_string()));
    }

    #[test]
    fn scan_config_defaults() {
        let config = ScanConfig::default();
        assert_eq!(config.rate, 10_000);
        assert_eq!(config.port, 21);
        assert!(config.limit.is_none());
        assert_eq!(config.depth, 0);
        assert_eq!(config.concurrency, DEFAULT_CONCURRENCY);
        assert_eq!(config.excludes.len(), DEFAULT_EXCLUDES.len());
        assert_eq!(config.scan_range, DEFAULT_SCAN_RANGE);
        assert_eq!(config.ftp.timeout_secs, 10);
    }

    #[test]
    fn scan_config_custom_limit() {
        let config = ScanConfig {
            limit: Some(100),
            ..ScanConfig::default()
        };
        assert_eq!(config.limit, Some(100));
    }

    #[test]
    fn parse_masscan_output_multiple_lines() {
        let output = "\
#masscan
open tcp 21 192.168.1.1 1707900000
open tcp 21 192.168.1.2 1707900001
open tcp 21 192.168.1.3 1707900002
# end";
        let ips: Vec<String> = output.lines().filter_map(parse_masscan_line).collect();
        assert_eq!(ips.len(), 3);
        assert_eq!(ips[0], "192.168.1.1");
        assert_eq!(ips[1], "192.168.1.2");
        assert_eq!(ips[2], "192.168.1.3");
    }
}

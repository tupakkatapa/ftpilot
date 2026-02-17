use std::fs;
use std::process::Command;

use clap::{Parser, Subcommand};
use ftpilot_cli::{FtpConfig, HostResult, ScanOpts, clone, ftp, scan};

#[derive(Parser)]
#[command(name = "ftpilot-cli", about = "FTP scanning and browsing toolkit")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List files on an FTP host
    Tree {
        /// IP address of the FTP host
        ip: String,
        /// Recursion depth (0 = root only)
        #[arg(short, long, default_value_t = 1)]
        depth: u32,
        /// Connection timeout in seconds
        #[arg(short, long, default_value_t = 10)]
        timeout: u64,
    },
    /// Scan the internet for FTP servers
    Scan {
        #[command(flatten)]
        opts: ScanOpts,
        /// Output file (JSON)
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Clone (mirror) an FTP directory
    Clone {
        /// IP address of the FTP host
        ip: String,
        /// Remote path to clone
        #[arg(default_value = "/")]
        path: String,
        /// Local output directory
        #[arg(short, long, default_value = ".")]
        output: String,
        /// Connection timeout in seconds
        #[arg(short, long, default_value_t = 10)]
        timeout: u64,
    },
    /// Open interactive lftp session
    Connect {
        /// IP address of the FTP host
        ip: String,
    },
}

fn main() {
    let cli = Cli::parse();

    if let Err(e) = run(cli) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match cli.command {
        Commands::Tree { ip, depth, timeout } => {
            let config = FtpConfig {
                timeout_secs: timeout,
                ..FtpConfig::default()
            };
            let files = ftp::tree_host(&ip, depth, &config)?;
            for file in &files {
                println!("{file}");
            }
            eprintln!("{} files found", files.len());
        }
        Commands::Scan { opts, output } => {
            run_scan_cmd(opts.to_scan_config(), output.as_deref())?;
        }
        Commands::Clone {
            ip,
            path,
            output,
            timeout,
        } => {
            let config = FtpConfig {
                timeout_secs: timeout,
                ..FtpConfig::default()
            };
            let count = clone::clone_host(&ip, &path, &output, &config)?;
            eprintln!("{count} files cloned");
        }
        Commands::Connect { ip } => {
            let status = Command::new("lftp").arg(format!("ftp://{ip}")).status()?;
            if !status.success() {
                std::process::exit(status.code().unwrap_or(1));
            }
        }
    }

    Ok(())
}

fn run_scan_cmd(
    scan_config: scan::ScanConfig,
    output: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let session_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_else(|_| "0".to_string(), |d| d.as_secs().to_string());
    ftp::init_log(&session_id);

    let rt = tokio::runtime::Runtime::new()?;

    let _guard = rt.enter();

    let (async_tx, mut async_rx) = tokio::sync::mpsc::unbounded_channel();

    let (_handle, _pid) = scan::run_scan_live(scan_config, async_tx)?;

    rt.block_on(async {
        let mut results: Vec<HostResult> = Vec::new();

        while let Some(event) = async_rx.recv().await {
            match event {
                scan::ScanEvent::Discovered(ip) => {
                    eprintln!("Discovered: {ip}");
                }
                scan::ScanEvent::Probed {
                    result,
                    duration_ms,
                } => {
                    eprintln!(
                        "Probed: {} ({} files, {duration_ms}ms)",
                        result.ip,
                        result.files.len()
                    );
                    results.push(result);
                }
                scan::ScanEvent::ProbeFailed {
                    ip,
                    error,
                    duration_ms,
                    timed_out,
                } => {
                    let tag = if timed_out { " TIMEOUT" } else { "" };
                    eprintln!("Failed: {ip} ({error}, {duration_ms}ms){tag}");
                }
                scan::ScanEvent::Error(msg) => {
                    eprintln!("Error: {msg}");
                }
                scan::ScanEvent::Done => break,
            }
        }

        if let Some(path) = output {
            let json = serde_json::to_string_pretty(&results)?;
            fs::write(path, json)?;
            ftp::fix_permissions(path);
            eprintln!("Results written to {path}");
        } else {
            let json = serde_json::to_string_pretty(&results)?;
            println!("{json}");
        }

        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn cli_tree_defaults() {
        let cli = Cli::parse_from(["ftpilot-cli", "tree", "1.2.3.4"]);
        match cli.command {
            Commands::Tree { ip, depth, timeout } => {
                assert_eq!(ip, "1.2.3.4");
                assert_eq!(depth, 1);
                assert_eq!(timeout, 10);
            }
            _ => panic!("expected Tree command"),
        }
    }

    #[test]
    fn cli_tree_custom_depth() {
        let cli = Cli::parse_from(["ftpilot-cli", "tree", "10.0.0.1", "-d", "3"]);
        match cli.command {
            Commands::Tree { depth, .. } => assert_eq!(depth, 3),
            _ => panic!("expected Tree command"),
        }
    }

    #[test]
    fn cli_scan_defaults() {
        let cli = Cli::parse_from(["ftpilot-cli", "scan"]);
        match cli.command {
            Commands::Scan { opts, output } => {
                assert_eq!(opts.rate, 10000);
                assert_eq!(opts.port, 21);
                assert!(output.is_none());
                assert!(opts.limit.is_none());
                assert_eq!(opts.depth, 1);
                assert_eq!(opts.timeout, 5);
                assert_eq!(opts.concurrency, 200);
                assert!(opts.probe_timeout.is_none());
            }
            _ => panic!("expected Scan command"),
        }
    }

    #[test]
    fn cli_scan_with_limit() {
        let cli = Cli::parse_from(["ftpilot-cli", "scan", "-l", "50"]);
        match cli.command {
            Commands::Scan { opts, .. } => assert_eq!(opts.limit, Some(50)),
            _ => panic!("expected Scan command"),
        }
    }

    #[test]
    fn cli_scan_with_output() {
        let cli = Cli::parse_from(["ftpilot-cli", "scan", "-o", "results.json"]);
        match cli.command {
            Commands::Scan { output, .. } => assert_eq!(output, Some("results.json".to_string())),
            _ => panic!("expected Scan command"),
        }
    }

    #[test]
    fn cli_clone_defaults() {
        let cli = Cli::parse_from(["ftpilot-cli", "clone", "5.6.7.8"]);
        match cli.command {
            Commands::Clone {
                ip,
                path,
                output,
                timeout,
            } => {
                assert_eq!(ip, "5.6.7.8");
                assert_eq!(path, "/");
                assert_eq!(output, ".");
                assert_eq!(timeout, 10);
            }
            _ => panic!("expected Clone command"),
        }
    }

    #[test]
    fn cli_clone_custom_path() {
        let cli = Cli::parse_from(["ftpilot-cli", "clone", "1.1.1.1", "/pub", "-o", "downloads"]);
        match cli.command {
            Commands::Clone { path, output, .. } => {
                assert_eq!(path, "/pub");
                assert_eq!(output, "downloads");
            }
            _ => panic!("expected Clone command"),
        }
    }

    #[test]
    fn cli_connect() {
        let cli = Cli::parse_from(["ftpilot-cli", "connect", "9.8.7.6"]);
        match cli.command {
            Commands::Connect { ip } => assert_eq!(ip, "9.8.7.6"),
            _ => panic!("expected Connect command"),
        }
    }
}

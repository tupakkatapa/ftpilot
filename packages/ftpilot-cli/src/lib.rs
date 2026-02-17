pub mod clone;
pub mod ftp;
pub mod scan;

pub use ftp::FileEntry;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostResult {
    pub ip: String,
    pub files: Vec<String>,
}

#[derive(Clone)]
pub struct FtpConfig {
    pub timeout_secs: u64,
    pub username: String,
    pub password: String,
}

impl Default for FtpConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 10,
            username: "anonymous".to_string(),
            password: "anon".to_string(),
        }
    }
}

/// Shared CLI flags for scan operations. Used by both `ftpilot` and `ftpilot-cli scan`.
#[derive(Debug, Clone, clap::Args)]
pub struct ScanOpts {
    /// Masscan rate (packets/sec)
    #[arg(short, long, default_value_t = 10000)]
    pub rate: u32,

    /// Port to scan
    #[arg(short, long, default_value_t = 21)]
    pub port: u16,

    /// Max hosts to probe
    #[arg(short, long)]
    pub limit: Option<usize>,

    /// FTP listing depth during probe
    #[arg(short, long, default_value_t = 1)]
    pub depth: u32,

    /// FTP connection timeout in seconds
    #[arg(short, long, default_value_t = 5)]
    pub timeout: u64,

    /// Max concurrent FTP probes
    #[arg(short, long, default_value_t = 200)]
    pub concurrency: usize,

    /// Total probe timeout in seconds (0 = no limit) [default: timeout*(depth+2)]
    #[arg(long)]
    pub probe_timeout: Option<u64>,
}

impl ScanOpts {
    /// Build an `FtpConfig` from these options.
    #[must_use]
    pub fn ftp_config(&self) -> FtpConfig {
        FtpConfig {
            timeout_secs: self.timeout,
            ..FtpConfig::default()
        }
    }

    /// Build a `ScanConfig` from these options.
    #[must_use]
    pub fn to_scan_config(&self) -> scan::ScanConfig {
        scan::ScanConfig {
            rate: self.rate,
            port: self.port,
            limit: self.limit,
            depth: self.depth,
            concurrency: self.concurrency,
            probe_timeout_secs: match self.probe_timeout {
                Some(0) => None,
                Some(v) => Some(v),
                None => Some(self.timeout * u64::from(self.depth + 2)),
            },
            ftp: self.ftp_config(),
            ..scan::ScanConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_result_serialize_roundtrip() {
        let host = HostResult {
            ip: "192.168.1.1".to_string(),
            files: vec!["/pub".to_string(), "/pub/readme.txt".to_string()],
        };
        let json = serde_json::to_string(&host).unwrap();
        let deserialized: HostResult = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.ip, "192.168.1.1");
        assert_eq!(deserialized.files.len(), 2);
        assert_eq!(deserialized.files[0], "/pub");
    }

    #[test]
    fn host_result_deserialize_json_array() {
        let json = r#"[
            {"ip": "10.0.0.1", "files": ["/a"]},
            {"ip": "10.0.0.2", "files": []}
        ]"#;
        let results: Vec<HostResult> = serde_json::from_str(json).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].ip, "10.0.0.1");
        assert_eq!(results[1].files.len(), 0);
    }

    #[test]
    fn host_result_deserialize_jsonl() {
        let jsonl = r#"{"ip": "1.2.3.4", "files": ["/test"]}
{"ip": "5.6.7.8", "files": ["/a", "/b"]}"#;
        let results: Vec<HostResult> = jsonl
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].ip, "1.2.3.4");
        assert_eq!(results[1].files.len(), 2);
    }

    #[test]
    fn host_result_empty_files() {
        let host = HostResult {
            ip: "0.0.0.0".to_string(),
            files: Vec::new(),
        };
        let json = serde_json::to_string(&host).unwrap();
        assert!(json.contains("\"files\":[]"));
    }

    #[test]
    fn ftp_config_default_values() {
        let config = FtpConfig::default();
        assert_eq!(config.timeout_secs, 10);
        assert_eq!(config.username, "anonymous");
        assert_eq!(config.password, "anon");
    }

    #[test]
    fn scan_opts_to_scan_config_default_probe_timeout() {
        let opts = ScanOpts {
            rate: 10000,
            port: 21,
            limit: None,
            depth: 1,
            timeout: 5,
            concurrency: 200,
            probe_timeout: None,
        };
        let config = opts.to_scan_config();
        // timeout * (depth + 2) = 5 * 3 = 15
        assert_eq!(config.probe_timeout_secs, Some(15));
        assert_eq!(config.ftp.timeout_secs, 5);
    }

    #[test]
    fn scan_opts_to_scan_config_explicit_probe_timeout() {
        let opts = ScanOpts {
            rate: 10000,
            port: 21,
            limit: None,
            depth: 1,
            timeout: 5,
            concurrency: 200,
            probe_timeout: Some(60),
        };
        assert_eq!(opts.to_scan_config().probe_timeout_secs, Some(60));
    }

    #[test]
    fn scan_opts_to_scan_config_zero_means_no_limit() {
        let opts = ScanOpts {
            rate: 10000,
            port: 21,
            limit: None,
            depth: 1,
            timeout: 5,
            concurrency: 200,
            probe_timeout: Some(0),
        };
        assert_eq!(opts.to_scan_config().probe_timeout_secs, None);
    }

    #[test]
    fn host_result_special_chars_in_files() {
        let host = HostResult {
            ip: "1.2.3.4".to_string(),
            files: vec!["/path with spaces/file.txt".to_string()],
        };
        let json = serde_json::to_string(&host).unwrap();
        let deserialized: HostResult = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.files[0], "/path with spaces/file.txt");
    }
}

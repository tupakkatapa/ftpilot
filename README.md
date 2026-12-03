# ftpilot

> [!WARNING]
> 100% vibecoded. Use at your own risk.

Internet-wide anonymous FTP scanner. Discovers open servers with masscan, probes for anonymous access, and lets you browse results in a TUI.

## Usage

Requires root for live scanning (masscan raw sockets). Outputs to `./scans/`, `./downloads/`, and `./logs/`.

### TUI

```sh
sudo nix run github:tupakkatapa/ftpilot -- --help
```

```
Interactive FTP scanner and browser

Usage: ftpilot [OPTIONS] [SCAN_FILE]

Arguments:
  [SCAN_FILE]  Existing scan results file (JSON/JSONL) to browse instead of live scanning

Options:
  -r, --rate <RATE>                    Masscan rate (packets/sec) [default: 10000]
  -p, --port <PORT>                    Port to scan [default: 21]
  -l, --limit <LIMIT>                  Max hosts to probe
  -d, --depth <DEPTH>                  FTP listing depth during probe [default: 1]
  -t, --timeout <TIMEOUT>              FTP connection timeout in seconds [default: 5]
  -c, --concurrency <CONCURRENCY>      Max concurrent FTP probes [default: 200]
      --probe-timeout <PROBE_TIMEOUT>  Total probe timeout in seconds (0 = no limit) [default: timeout*(depth+2)]
  -h, --help                           Print help
```

### CLI

```sh
sudo nix run github:tupakkatapa/ftpilot-cli -- --help
```

```
FTP scanning and browsing toolkit

Usage: ftpilot-cli <COMMAND>

Commands:
  tree     List files on an FTP host
  scan     Scan the internet for FTP servers
  clone    Clone (mirror) an FTP directory
  connect  Open interactive lftp session
  help     Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

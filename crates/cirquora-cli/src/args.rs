use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "cirquora",
    version,
    about = "Control the Cirquora Tor proxy daemon",
    after_help = "Exit codes: 0 ok, 1 error, 2 usage, 3 daemon not running, 4 not found, 5 invalid config, \
6 port conflict, 7 limit exceeded, 8 no exit for geo policy, 9 timeout, 10 partial success."
)]
pub struct Cli {
    /// Machine-readable output (one JSON document per command).
    #[arg(long, global = true)]
    pub json: bool,
    /// Daemon socket / pipe path (default: per-user runtime location; env CIRQUORA_SOCKET).
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    /// Request timeout in seconds (default 10; 240 for start/restart, 120 for rotate).
    #[arg(long, global = true, value_name = "SECS")]
    pub timeout: Option<u64>,
    /// Disable ANSI colors (also honors NO_COLOR).
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Suppress non-essential output.
    #[arg(short, long, global = true)]
    pub quiet: bool,
    /// Increase client-side verbosity.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Daemon and engine state, endpoint counts, traffic.
    Status,
    /// List proxy endpoints.
    List(ListArgs),
    /// Start endpoints.
    Start(StartArgs),
    /// Stop endpoints.
    Stop(StopArgs),
    /// New identity: obtain a new exit IP for endpoints (others keep theirs).
    Rotate(RotateArgs),
    /// Show one endpoint in detail.
    Inspect(InspectArgs),
    /// Application settings, profile export/import.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Manage groups.
    #[command(subcommand)]
    Groups(GroupsCmd),
    /// Show (and follow) the activity log.
    Logs(LogsArgs),
    /// Local GeoIP database (exit IP -> country / city / ASN): status and update check.
    #[command(subcommand)]
    Geoip(GeoipCmd),
    /// Usage statistics: exit IPs seen and used, traffic, identity changes (local, measured only).
    Stats(StatsArgs),
    /// Whole-system mode: send all TCP traffic of this computer through Tor, with the IP-exposure
    /// protection (kill switch). Needs the privileged helper `cirquora-netd`.
    #[command(subcommand)]
    System(SystemCmd),
    /// Client, daemon and engine versions.
    Version,
    /// Control the background daemon process.
    #[command(subcommand)]
    Daemon(DaemonCmd),
}

#[derive(Subcommand, Debug)]
pub enum SystemCmd {
    /// Connect the chosen mode and wait until it carries traffic.
    Connect(SystemConnectArgs),
    /// Disconnect whole-system mode (block, tear down, disarm). Proxy endpoints are not touched.
    Disconnect(SystemDisconnectArgs),
    /// State, protection, lanes alive, exit countries, latency, traffic.
    Status,
    /// One line per Tor lane: state, exit IP and country, latency, flows, traffic.
    Lanes,
    /// New identity ("new IP") for the given lanes (all lanes when none are given).
    Refresh(SystemRefreshArgs),
    /// Emergency restore: remove every rule, route, TUN device and DNS override. Works without the daemon.
    Restore(SystemRestoreArgs),
    /// Switch the IP-exposure protection (kill switch) on or off.
    Protection(SystemProtectionArgs),
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeArg {
    /// All TCP traffic of this computer through Tor (TUN + kill switch).
    WholeSystem,
    /// Local proxy endpoints; applications opt in.
    ProxyPool,
}

#[derive(Args, Debug)]
pub struct SystemConnectArgs {
    /// What to connect (default: whole-system).
    #[arg(long, value_enum)]
    pub mode: Option<ModeArg>,
    /// Number of simultaneous Tor lanes, 8 to 22 (saved; default: the saved value, 12).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(8..=22))]
    pub lanes: Option<u8>,
    /// Connect WITHOUT the IP-exposure protection: if Tor fails your real IP address is exposed. Saved
    /// until you run `cirquora system protection on`. Needs confirmation.
    #[arg(long)]
    pub no_protection: bool,
    /// WEAKENS the kill switch: accept an engine whose Tor relay list is incomplete (the C Tor engine), so
    /// the firewall permit for Tor's own connections is best-effort. Only for this connect, never saved.
    /// Without it such an engine is refused while the protection is on. Needs confirmation.
    #[arg(long)]
    pub accept_incomplete_relay_list: bool,
    /// Return as soon as the rules and the TUN are in place; do not wait for the lanes.
    #[arg(long)]
    pub no_wait: bool,
    /// Do not ask for confirmation (needed with --no-protection / --accept-incomplete-relay-list when not interactive).
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct SystemDisconnectArgs {
    /// Also run the emergency restore afterwards (removes anything left over).
    #[arg(long)]
    pub restore_network: bool,
}

#[derive(Args, Debug)]
pub struct SystemRefreshArgs {
    /// Lane ids (see `cirquora system lanes`); none = every lane.
    pub lanes: Vec<u8>,
}

#[derive(Args, Debug)]
pub struct SystemRestoreArgs {
    /// Print what would be removed; change nothing (never contacts the daemon).
    #[arg(long)]
    pub dry_run: bool,
    /// With --dry-run only: show the commands of another platform (linux, macos, windows).
    #[arg(long, value_name = "OS")]
    pub platform: Option<String>,
    /// Do not ask for confirmation.
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchArg {
    On,
    Off,
}

#[derive(Args, Debug)]
pub struct SystemProtectionArgs {
    #[arg(value_enum)]
    pub state: SwitchArg,
    /// Do not ask for confirmation (switching OFF always needs one).
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct StatsArgs {
    #[command(subcommand)]
    pub cmd: Option<StatsCmd>,
    /// Time range of the summary.
    #[arg(long, value_enum, default_value_t = RangeArg::Week)]
    pub range: RangeArg,
}

#[derive(Subcommand, Debug)]
pub enum StatsCmd {
    /// Table of the exit IPs seen (traffic, uses, time, last seen).
    Exits(StatsExitsArgs),
    /// Export the exit-IP statistics (never contains destinations or clients).
    Export(StatsExportArgs),
    /// Delete all statistics (collection continues if enabled).
    Reset(StatsResetArgs),
}

#[derive(Args, Debug)]
pub struct StatsExitsArgs {
    /// Sort order.
    #[arg(long, value_enum, default_value_t = ExitSortArg::Traffic)]
    pub sort: ExitSortArg,
    /// Number of rows (1-1000).
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=1000))]
    pub limit: u32,
    /// Rows to skip (paging).
    #[arg(long, default_value_t = 0)]
    pub offset: u32,
    /// Only rows matching an IP prefix, country code, ASN or organization.
    #[arg(long)]
    pub search: Option<String>,
}

#[derive(Args, Debug)]
pub struct StatsExportArgs {
    #[arg(long, value_enum, default_value_t = StatsFormatArg::Json)]
    pub format: StatsFormatArg,
    /// Write to a file (mode 0600) instead of stdout.
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub struct StatsResetArgs {
    /// Do not ask for confirmation (required when not interactive).
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeArg {
    Day,
    Week,
    Month,
    Year,
    All,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitSortArg {
    /// Most bytes first.
    Traffic,
    /// Most uses first.
    Used,
    /// Longest time held first.
    Time,
    /// Most recently seen first.
    Last,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsFormatArg {
    Json,
    Csv,
}

#[derive(Subcommand, Debug)]
pub enum GeoipCmd {
    /// Database version (build date), last check / update, source and state.
    Status,
    /// Check for a newer database now and wait for the result (the app also does this on its own).
    Update(GeoipUpdateArgs),
}

#[derive(Args, Debug)]
pub struct GeoipUpdateArgs {
    /// Only trigger the check; do not wait for it to finish.
    #[arg(long)]
    pub no_wait: bool,
}

#[derive(Subcommand, Debug)]
pub enum DaemonCmd {
    /// Stop the daemon gracefully (stops all endpoints, releases ports and the socket).
    Stop,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    /// Only endpoints in this group (name or id).
    #[arg(long)]
    pub group: Option<String>,
    /// Only endpoints in this health state.
    #[arg(long)]
    pub state: Option<String>,
    /// Only endpoints with this observed exit country (ISO code).
    #[arg(long)]
    pub country: Option<String>,
    /// Sort field.
    #[arg(long, value_enum, default_value_t = SortField::Name)]
    pub sort: SortField,
    /// Omit the table header.
    #[arg(long)]
    pub no_header: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum SortField {
    Id,
    Name,
    Status,
    Group,
    Port,
    Country,
    Latency,
    Uptime,
}

#[derive(Args, Debug)]
pub struct Selector {
    /// Endpoint ids (or unique id prefixes) or names.
    pub targets: Vec<String>,
    /// All endpoints of this group (name or id).
    #[arg(long)]
    pub group: Option<String>,
    /// Every endpoint.
    #[arg(long)]
    pub all: bool,
}

#[derive(Args, Debug)]
pub struct StartArgs {
    #[command(flatten)]
    pub sel: Selector,
    /// Do not wait for the endpoint to become ready.
    #[arg(long)]
    pub no_wait: bool,
}

#[derive(Args, Debug)]
pub struct RotateArgs {
    #[command(flatten)]
    pub sel: Selector,
    /// Do not wait for the new exit IP (rotation continues in the daemon).
    #[arg(long)]
    pub no_wait: bool,
}

#[derive(Args, Debug)]
pub struct StopArgs {
    #[command(flatten)]
    pub sel: Selector,
    /// Close active connections immediately (accepted; draining is bounded by the daemon).
    #[arg(long)]
    pub force: bool,
    /// Do not ask for confirmation.
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct InspectArgs {
    pub target: String,
    /// Number of recent events to show.
    #[arg(long, default_value_t = 10)]
    pub events: u32,
}

#[derive(Subcommand, Debug)]
pub enum ConfigCmd {
    /// Print settings (all, or one key such as `limits.max_endpoints`).
    Get { key: Option<String> },
    /// Change one setting. The value is parsed as JSON when possible, else used as a string.
    Set { key: String, value: String },
    /// Export a versioned profile (no secrets).
    Export {
        #[arg(long, value_enum, default_value_t = FormatArg::Json)]
        format: FormatArg,
        /// Write to a file instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Validate and import a profile (.json or .toml).
    Import {
        file: PathBuf,
        /// Validate only; change nothing.
        #[arg(long)]
        dry_run: bool,
        /// Replace all endpoints/groups instead of merging.
        #[arg(long)]
        replace: bool,
    },
    /// Print data/config directories and the daemon socket path.
    Path,
    /// Validate a profile file (asks the daemon for a dry run).
    Validate { file: PathBuf },
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatArg {
    Json,
    Toml,
}

#[derive(Subcommand, Debug)]
pub enum GroupsCmd {
    List,
    Show {
        group: String,
    },
    Create {
        name: String,
    },
    Delete {
        group: String,
        #[arg(short, long)]
        yes: bool,
    },
    Start {
        group: String,
    },
    Stop {
        group: String,
    },
}

#[derive(Args, Debug)]
pub struct LogsArgs {
    /// Minimum level.
    #[arg(long, value_enum)]
    pub level: Option<LevelArg>,
    #[arg(long)]
    pub component: Option<String>,
    /// Only entries newer than a duration (30s, 10m, 2h, 1d), unix seconds or RFC 3339 UTC.
    #[arg(long)]
    pub since: Option<String>,
    /// Number of entries to show.
    #[arg(short = 'n', long, default_value_t = 50)]
    pub lines: u32,
    /// Keep streaming new entries until interrupted.
    #[arg(short = 'f', long)]
    pub follow: bool,
    /// Only entries containing this text (case-insensitive).
    #[arg(long)]
    pub grep: Option<String>,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum LevelArg {
    Error,
    Warn,
    Info,
    Debug,
}

use crate::version::{
    APP_VERSION, BUILD_GIT_BRANCH, BUILD_GIT_SHA, BUILD_IS_OFFICIAL_RELEASE_RAW,
    BUILD_IS_RELEASE_TAG_RAW,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

pub const OFFICIAL_GITHUB_API_BASE: &str = "https://api.github.com/repos/Niketion/flowdepth";
pub const PERIODIC_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const OFFICIAL_REPOSITORY_URL_PREFIX: &str = "https://github.com/Niketion/flowdepth/";
const GITHUB_OBJECTS_URL_PREFIX: &str = "https://objects.githubusercontent.com/";
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseChannel {
    Stable,
    Rc,
    Develop,
    Development,
}

impl ReleaseChannel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Rc => "RC (Prerelease)",
            Self::Develop => "Develop (Prerelease)",
            Self::Development => "Development",
        }
    }
}

/// SemVer 2.0 prerelease identifier. Variant order is significant: `Numeric`
/// identifiers compare before `AlphaNumeric` identifiers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrereleaseId {
    Numeric(u64),
    AlphaNumeric(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<PrereleaseId>,
}

impl SemVer {
    /// Parses SemVer 2.0 versions with an optional leading `v`/`V` and ignores
    /// `+build` metadata.
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        let trimmed = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let core_and_prerelease = trimmed
            .split_once('+')
            .map_or(trimmed, |(main, _build)| main);
        let (core, prerelease) = match core_and_prerelease.split_once('-') {
            Some((core, prerelease)) => (core, Some(prerelease)),
            None => (core_and_prerelease, None),
        };
        let mut core_parts = core.split('.');
        let major = parse_numeric_identifier(core_parts.next()?)?;
        let minor = parse_numeric_identifier(core_parts.next()?)?;
        let patch = parse_numeric_identifier(core_parts.next()?)?;
        if core_parts.next().is_some() {
            return None;
        }
        let prerelease = match prerelease {
            Some(prerelease) => {
                if prerelease.is_empty() {
                    return None;
                }
                let mut identifiers = Vec::new();
                for identifier in prerelease.split('.') {
                    if identifier.is_empty() {
                        return None;
                    }
                    if identifier.bytes().all(|byte| byte.is_ascii_digit()) {
                        identifiers.push(PrereleaseId::Numeric(identifier.parse().ok()?));
                    } else if identifier
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                    {
                        identifiers.push(PrereleaseId::AlphaNumeric(identifier.to_string()));
                    } else {
                        return None;
                    }
                }
                identifiers
            }
            None => Vec::new(),
        };
        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

fn parse_numeric_identifier(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: &[PrereleaseId], right: &[PrereleaseId]) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (a, b) in left.iter().zip(right.iter()) {
                let ordering = a.cmp(b);
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            left.len().cmp(&right.len())
        }
    }
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            f.write_str("-")?;
            for (index, id) in self.prerelease.iter().enumerate() {
                if index > 0 {
                    f.write_str(".")?;
                }
                match id {
                    PrereleaseId::Numeric(value) => write!(f, "{value}")?,
                    PrereleaseId::AlphaNumeric(value) => f.write_str(value)?,
                }
            }
        }
        Ok(())
    }
}

/// Returns the release-candidate number for SemVer prerelease identifiers
/// written as either `rcN` or `rc.N`.
fn rc_number(semver: &SemVer) -> Option<u64> {
    match semver.prerelease.as_slice() {
        [PrereleaseId::AlphaNumeric(identifier)] => identifier
            .strip_prefix("rc")
            .filter(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse().ok()),
        [
            PrereleaseId::AlphaNumeric(identifier),
            PrereleaseId::Numeric(number),
        ] if identifier == "rc" => Some(*number),
        _ => None,
    }
}

fn is_rc_prerelease(semver: &SemVer) -> bool {
    rc_number(semver).is_some()
}

fn canonical_rc_version(semver: &SemVer, number: u64) -> String {
    format!(
        "v{}.{}.{}-rc{number}",
        semver.major, semver.minor, semver.patch
    )
}

fn rc_channel_version_label(semver: &SemVer) -> String {
    match rc_number(semver) {
        Some(number) => canonical_rc_version(semver, number),
        None => format!("v{semver}"),
    }
}

fn compare_rc_channel_versions(left: &SemVer, right: &SemVer) -> Ordering {
    left.major
        .cmp(&right.major)
        .then_with(|| left.minor.cmp(&right.minor))
        .then_with(|| left.patch.cmp(&right.patch))
        .then_with(|| match (rc_number(left), rc_number(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            (Some(_), None) if right.prerelease.is_empty() => Ordering::Less,
            (None, Some(_)) if left.prerelease.is_empty() => Ordering::Greater,
            _ => compare_prerelease(&left.prerelease, &right.prerelease),
        })
}

enum InstalledReleaseClass {
    Stable,
    Rc(SemVer),
    Develop,
    Development,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledBuild {
    pub app_version: String,
    pub git_sha: Option<String>,
    pub git_branch: Option<String>,
    pub is_release_tag: bool,
    pub is_official_release: bool,
}

impl InstalledBuild {
    pub fn current() -> Self {
        Self {
            app_version: APP_VERSION.to_string(),
            git_sha: BUILD_GIT_SHA
                .map(str::trim)
                .filter(|sha| !sha.is_empty())
                .map(str::to_string),
            git_branch: BUILD_GIT_BRANCH
                .map(str::trim)
                .filter(|branch| !branch.is_empty())
                .map(str::to_string),
            is_release_tag: matches!(BUILD_IS_RELEASE_TAG_RAW, Some("true")),
            is_official_release: matches!(BUILD_IS_OFFICIAL_RELEASE_RAW, Some("true")),
        }
    }

    fn release_class(&self) -> InstalledReleaseClass {
        if self.is_official_release {
            // The build script sets this marker only after it validates the
            // Release workflow dispatch metadata, the main branch, and the
            // expected Cargo version. Tag detection remains metadata and is
            // not required for untagged official workflow artifacts.
            if let Some(semver) = self.semver()
                && is_rc_prerelease(&semver)
            {
                InstalledReleaseClass::Rc(semver)
            } else {
                InstalledReleaseClass::Stable
            }
        } else if self.git_branch.as_deref() == Some("develop") {
            // Legacy develop release artifacts and local develop checkouts
            // lack the validated official marker, so they stay on the
            // historical Develop channel.
            InstalledReleaseClass::Develop
        } else {
            InstalledReleaseClass::Development
        }
    }

    pub fn channel(&self) -> ReleaseChannel {
        match self.release_class() {
            InstalledReleaseClass::Stable => ReleaseChannel::Stable,
            InstalledReleaseClass::Rc(_) => ReleaseChannel::Rc,
            InstalledReleaseClass::Develop => ReleaseChannel::Develop,
            InstalledReleaseClass::Development => ReleaseChannel::Development,
        }
    }

    pub fn display_version(&self) -> String {
        let base = if self.app_version.starts_with('v') || self.app_version.starts_with('V') {
            self.app_version.clone()
        } else {
            format!("v{}", self.app_version)
        };
        match self.channel() {
            ReleaseChannel::Stable => base,
            ReleaseChannel::Rc => self
                .semver()
                .and_then(|semver| {
                    rc_number(&semver).map(|number| canonical_rc_version(&semver, number))
                })
                .unwrap_or(base),
            ReleaseChannel::Develop => {
                let mut label = format!("{base}-develop");
                if let Some(sha) = self.git_sha.as_deref() {
                    let _ = write!(label, " ({})", short_sha(sha));
                }
                label
            }
            ReleaseChannel::Development => {
                let mut label = format!("{base}-dev");
                match (self.git_branch.as_deref(), self.git_sha.as_deref()) {
                    (Some(branch), Some(sha)) => {
                        let _ = write!(label, " ({branch} @ {})", short_sha(sha));
                    }
                    (Some(branch), None) => {
                        let _ = write!(label, " ({branch})");
                    }
                    (None, Some(sha)) => {
                        let _ = write!(label, " ({})", short_sha(sha));
                    }
                    (None, None) => {}
                }
                label
            }
        }
    }

    pub fn semver(&self) -> Option<SemVer> {
        SemVer::parse(&self.app_version)
    }
}

fn short_sha(sha: &str) -> String {
    sha.trim().chars().take(7).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPlatform {
    WindowsX64,
    MacOsUniversal,
    LinuxX64,
    Other,
}

impl TargetPlatform {
    pub const fn current() -> Self {
        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Self::WindowsX64
        } else if cfg!(target_os = "macos") {
            Self::MacOsUniversal
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Self::LinuxX64
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseAvailability {
    DownloadableRelease,
    ReleaseWithoutBinary,
    SourceTagOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub installed_version: String,
    pub available_version: String,
    pub tag_name: String,
    pub channel: ReleaseChannel,
    pub release_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub availability: ReleaseAvailability,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate {
        latest_version: String,
        channel: ReleaseChannel,
        release_url: Option<String>,
    },
    UpdateAvailable(AvailableUpdate),
    CannotCompare {
        installed_version: String,
        latest_version: Option<String>,
        channel: ReleaseChannel,
        release_url: Option<String>,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckError {
    RateLimited {
        retry_after_epoch_secs: Option<i64>,
        message: String,
    },
    Offline(String),
    Http {
        status: u16,
        message: String,
    },
    Parse(String),
}

impl std::fmt::Display for UpdateCheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited { message, .. } => {
                write!(f, "GitHub API rate limit exceeded: {message}")
            }
            Self::Offline(message) => write!(f, "GitHub request failed: {message}"),
            Self::Http { status, message } => {
                write!(f, "GitHub API returned HTTP {status}: {message}")
            }
            Self::Parse(message) => write!(f, "Invalid GitHub API response: {message}"),
        }
    }
}

impl std::error::Error for UpdateCheckError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubTag {
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct CachedReleaseSnapshot {
    pub releases_etag: Option<String>,
    pub tags_etag: Option<String>,
    pub releases: Vec<GitHubRelease>,
    pub tags: Vec<GitHubTag>,
}

#[derive(Debug, Clone)]
pub struct CheckResponse {
    pub outcome: UpdateOutcome,
    pub snapshot: CachedReleaseSnapshot,
    pub checked_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckStatus {
    Idle,
    Checking,
    Checked(UpdateOutcome),
    Error(UpdateCheckError),
}

#[derive(Debug, Clone)]
pub struct UpdateState {
    pub installed: InstalledBuild,
    pub automatic_checks: bool,
    pub dismissed_version: Option<String>,
    pub status: UpdateCheckStatus,
    pub last_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub next_auto_check_at: Option<Instant>,
    pub rate_limit_reset_at: Option<chrono::DateTime<chrono::Utc>>,
    pub cached_snapshot: CachedReleaseSnapshot,
    pub in_flight: bool,
    pub status_changed_at: Option<Instant>,
}

impl UpdateState {
    pub fn new(automatic_checks: bool, dismissed_version: Option<String>) -> Self {
        Self::with_installed(
            InstalledBuild::current(),
            automatic_checks,
            dismissed_version,
        )
    }

    pub fn with_installed(
        installed: InstalledBuild,
        automatic_checks: bool,
        dismissed_version: Option<String>,
    ) -> Self {
        Self {
            installed,
            automatic_checks,
            dismissed_version,
            status: UpdateCheckStatus::Idle,
            last_checked_at: None,
            next_auto_check_at: None,
            rate_limit_reset_at: None,
            cached_snapshot: CachedReleaseSnapshot::default(),
            in_flight: false,
            status_changed_at: None,
        }
    }

    pub fn should_run_startup_check(&self) -> bool {
        self.automatic_checks && !self.in_flight
    }

    fn rate_limited_at(&self, utc_now: chrono::DateTime<chrono::Utc>) -> bool {
        self.rate_limit_reset_at
            .is_some_and(|reset_at| utc_now < reset_at)
    }

    pub fn should_run_periodic_check(
        &self,
        now: Instant,
        utc_now: chrono::DateTime<chrono::Utc>,
    ) -> bool {
        if !self.automatic_checks || self.in_flight || self.rate_limited_at(utc_now) {
            return false;
        }
        self.next_auto_check_at.is_none_or(|next| now >= next)
    }

    pub fn begin_check(
        &mut self,
        manual: bool,
        now: Instant,
        utc_now: chrono::DateTime<chrono::Utc>,
    ) -> bool {
        if self.in_flight {
            return false;
        }
        if !manual && (!self.automatic_checks || self.rate_limited_at(utc_now)) {
            return false;
        }
        self.in_flight = true;
        self.status = UpdateCheckStatus::Checking;
        self.status_changed_at = Some(now);
        true
    }

    pub fn apply_result(&mut self, result: Result<CheckResponse, UpdateCheckError>, now: Instant) {
        self.in_flight = false;
        self.status_changed_at = Some(now);
        match result {
            Ok(response) => {
                self.last_checked_at = Some(response.checked_at);
                self.cached_snapshot = response.snapshot;
                self.rate_limit_reset_at = None;
                self.status = UpdateCheckStatus::Checked(response.outcome);
            }
            Err(error) => {
                self.last_checked_at = Some(chrono::Utc::now());
                if let UpdateCheckError::RateLimited {
                    retry_after_epoch_secs,
                    ..
                } = &error
                {
                    let retry_after = *retry_after_epoch_secs;
                    self.rate_limit_reset_at = Some(
                        retry_after
                            .and_then(|epoch| chrono::DateTime::from_timestamp(epoch, 0))
                            .unwrap_or_else(|| chrono::Utc::now() + chrono::Duration::minutes(5)),
                    );
                }
                self.status = UpdateCheckStatus::Error(error);
            }
        }
        self.next_auto_check_at = self.automatic_checks.then(|| now + PERIODIC_CHECK_INTERVAL);
    }

    pub fn set_automatic_checks(&mut self, enabled: bool, now: Instant) {
        self.automatic_checks = enabled;
        self.next_auto_check_at = enabled.then(|| now + PERIODIC_CHECK_INTERVAL);
    }

    pub fn visible_notification(&self) -> Option<&AvailableUpdate> {
        match &self.status {
            UpdateCheckStatus::Checked(UpdateOutcome::UpdateAvailable(update))
                if self.dismissed_version.as_deref() != Some(update.tag_name.as_str()) =>
            {
                Some(update)
            }
            _ => None,
        }
    }

    pub fn dismiss_notification(&mut self, tag_name: String) {
        self.dismissed_version = Some(tag_name);
    }

    pub fn latest_known_version(&self) -> Option<&str> {
        match &self.status {
            UpdateCheckStatus::Checked(UpdateOutcome::UpdateAvailable(update)) => {
                Some(update.available_version.as_str())
            }
            UpdateCheckStatus::Checked(UpdateOutcome::UpToDate { latest_version, .. }) => {
                Some(latest_version.as_str())
            }
            UpdateCheckStatus::Checked(UpdateOutcome::CannotCompare { latest_version, .. }) => {
                latest_version.as_deref()
            }
            UpdateCheckStatus::Idle | UpdateCheckStatus::Checking | UpdateCheckStatus::Error(_) => {
                None
            }
        }
    }

    pub fn status_summary(&self) -> String {
        match &self.status {
            UpdateCheckStatus::Idle => "Not checked yet".to_string(),
            UpdateCheckStatus::Checking => "Checking for updates…".to_string(),
            UpdateCheckStatus::Checked(UpdateOutcome::UpToDate { latest_version, .. }) => {
                format!("Up to date (latest: {latest_version})")
            }
            UpdateCheckStatus::Checked(UpdateOutcome::UpdateAvailable(update)) => {
                match update.availability {
                    ReleaseAvailability::DownloadableRelease => {
                        format!("Update available: {}", update.available_version)
                    }
                    ReleaseAvailability::ReleaseWithoutBinary => {
                        format!(
                            "Update available: {} (no binary for this platform)",
                            update.available_version
                        )
                    }
                    ReleaseAvailability::SourceTagOnly => {
                        format!(
                            "Update available: {} (source tag only · no binary release)",
                            update.available_version
                        )
                    }
                }
            }
            UpdateCheckStatus::Checked(UpdateOutcome::CannotCompare { reason, .. }) => {
                format!("Cannot compare versions: {reason}")
            }
            UpdateCheckStatus::Error(error) => format!("Update check failed: {error}"),
        }
    }
}

pub fn parse_develop_tag_sha(tag: &str) -> Option<&str> {
    let sha = tag.strip_prefix("develop-")?;
    if sha.len() >= 7 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(sha)
    } else {
        None
    }
}

pub fn select_platform_asset(
    assets: &[GitHubAsset],
    platform: TargetPlatform,
) -> Option<&GitHubAsset> {
    select_asset_with(assets, platform, |_| true)
}

fn select_asset_with(
    assets: &[GitHubAsset],
    platform: TargetPlatform,
    accept: impl Fn(&GitHubAsset) -> bool,
) -> Option<&GitHubAsset> {
    let mut fallback = None;
    for asset in assets {
        if !accept(asset) || !asset_matches_platform(&asset.name, platform) {
            continue;
        }
        if asset_name_mentions_platform(&asset.name, platform) {
            return Some(asset);
        }
        if fallback.is_none() {
            fallback = Some(asset);
        }
    }
    fallback
}

fn asset_matches_platform(name: &str, platform: TargetPlatform) -> bool {
    let name = name.to_ascii_lowercase();
    if [".sha256", ".sha512", ".md5", ".sig", ".asc"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
    {
        return false;
    }
    match platform {
        TargetPlatform::WindowsX64 => [".zip", ".exe", ".msi"]
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        TargetPlatform::MacOsUniversal => [".tar.gz", ".dmg"]
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        TargetPlatform::LinuxX64 => [".tar.gz", ".appimage"]
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        TargetPlatform::Other => false,
    }
}

fn asset_name_mentions_platform(name: &str, platform: TargetPlatform) -> bool {
    let name = name.to_ascii_lowercase();
    match platform {
        TargetPlatform::WindowsX64 => {
            name.contains("windows") || name.contains("win64") || name.contains("win-")
        }
        TargetPlatform::MacOsUniversal => {
            name.contains("macos")
                || name.contains("darwin")
                || name.contains("osx")
                || name.contains("mac")
        }
        TargetPlatform::LinuxX64 => name.contains("linux"),
        TargetPlatform::Other => false,
    }
}

fn is_trusted_release_url(url: &str) -> bool {
    url.starts_with(OFFICIAL_REPOSITORY_URL_PREFIX) || url.starts_with(GITHUB_OBJECTS_URL_PREFIX)
}

fn canonical_release_url(tag_name: &str) -> String {
    format!("https://github.com/Niketion/flowdepth/releases/tag/{tag_name}")
}

fn validated_release_url(url: &str, tag_name: &str) -> String {
    if is_trusted_release_url(url) {
        url.to_string()
    } else {
        canonical_release_url(tag_name)
    }
}

pub fn evaluate_update(
    installed: &InstalledBuild,
    releases: &[GitHubRelease],
    tags: &[GitHubTag],
    platform: TargetPlatform,
) -> UpdateOutcome {
    match installed.release_class() {
        InstalledReleaseClass::Stable => evaluate_stable(installed, releases, tags, platform),
        InstalledReleaseClass::Rc(semver) => evaluate_rc(installed, &semver, releases, platform),
        InstalledReleaseClass::Develop => evaluate_develop(installed, releases, platform),
        InstalledReleaseClass::Development => evaluate_development(installed, releases, platform),
    }
}

fn evaluate_stable(
    installed: &InstalledBuild,
    releases: &[GitHubRelease],
    tags: &[GitHubTag],
    platform: TargetPlatform,
) -> UpdateOutcome {
    let stable_release = newest_stable_release(releases);
    let installed_semver = match installed.semver() {
        Some(semver) => semver,
        None => {
            let (latest_version, release_url) = match &stable_release {
                Some((semver, release)) => (
                    Some(format!("v{semver}")),
                    Some(validated_release_url(&release.html_url, &release.tag_name)),
                ),
                None => (None, None),
            };
            return UpdateOutcome::CannotCompare {
                installed_version: installed.display_version(),
                latest_version,
                channel: ReleaseChannel::Stable,
                release_url,
                reason: "Installed version is not a valid SemVer string".to_string(),
            };
        }
    };

    if let Some((semver, release)) = &stable_release
        && semver.cmp(&installed_semver) == Ordering::Greater
    {
        return UpdateOutcome::UpdateAvailable(stable_available_update(
            installed, semver, release, platform,
        ));
    }

    let higher_tag = tags
        .iter()
        .filter_map(|tag| {
            let semver = parse_stable_tag_semver(&tag.name)?;
            (semver.cmp(&installed_semver) == Ordering::Greater).then_some((semver, tag))
        })
        .max_by(|(left, _), (right, _)| left.cmp(right));

    if let Some((semver, tag)) = higher_tag {
        return UpdateOutcome::UpdateAvailable(AvailableUpdate {
            installed_version: installed.display_version(),
            available_version: format!("v{semver}"),
            tag_name: tag.name.clone(),
            channel: ReleaseChannel::Stable,
            release_url: canonical_release_url(&tag.name),
            download_url: None,
            asset_name: None,
            availability: ReleaseAvailability::SourceTagOnly,
            published_at: None,
        });
    }

    let latest_stable_tag = tags
        .iter()
        .filter_map(|tag| parse_stable_tag_semver(&tag.name).map(|semver| (semver, tag)))
        .max_by(|(left, _), (right, _)| left.cmp(right));

    let (latest_version, release_url) = match (&stable_release, latest_stable_tag) {
        (Some((release_semver, _)), Some((tag_semver, tag)))
            if tag_semver.cmp(release_semver) == Ordering::Greater =>
        {
            (
                format!("v{tag_semver}"),
                Some(canonical_release_url(&tag.name)),
            )
        }
        (Some((release_semver, release)), _) => (
            format!("v{release_semver}"),
            Some(validated_release_url(&release.html_url, &release.tag_name)),
        ),
        (None, Some((tag_semver, tag))) => (
            format!("v{tag_semver}"),
            Some(canonical_release_url(&tag.name)),
        ),
        (None, None) => (format!("v{installed_semver}"), None),
    };

    UpdateOutcome::UpToDate {
        latest_version,
        channel: ReleaseChannel::Stable,
        release_url,
    }
}

fn evaluate_rc(
    installed: &InstalledBuild,
    installed_semver: &SemVer,
    releases: &[GitHubRelease],
    platform: TargetPlatform,
) -> UpdateOutcome {
    let newest = newest_rc_channel_release(releases);
    if let Some((semver, release)) = &newest
        && compare_rc_channel_versions(semver, installed_semver) == Ordering::Greater
    {
        let channel = if is_rc_prerelease(semver) {
            ReleaseChannel::Rc
        } else {
            ReleaseChannel::Stable
        };
        return UpdateOutcome::UpdateAvailable(channel_available_update(
            installed, semver, release, channel, platform,
        ));
    }

    let (latest_version, release_url) = match &newest {
        Some((semver, release))
            if compare_rc_channel_versions(semver, installed_semver) == Ordering::Equal =>
        {
            (
                rc_channel_version_label(semver),
                Some(validated_release_url(&release.html_url, &release.tag_name)),
            )
        }
        _ => (installed.display_version(), None),
    };

    UpdateOutcome::UpToDate {
        latest_version,
        channel: ReleaseChannel::Rc,
        release_url,
    }
}

fn evaluate_develop(
    installed: &InstalledBuild,
    releases: &[GitHubRelease],
    platform: TargetPlatform,
) -> UpdateOutcome {
    let stable_release = newest_stable_release(releases);
    let installed_semver = installed.semver();
    if let (Some(installed_semver), Some((semver, release))) = (&installed_semver, &stable_release)
        && semver.cmp(installed_semver) == Ordering::Greater
    {
        return UpdateOutcome::UpdateAvailable(stable_available_update(
            installed, semver, release, platform,
        ));
    }

    let Some((newest, newest_sha)) = newest_develop_release(releases) else {
        return UpdateOutcome::CannotCompare {
            installed_version: installed.display_version(),
            latest_version: None,
            channel: ReleaseChannel::Develop,
            release_url: None,
            reason: "No published develop prereleases were found".to_string(),
        };
    };

    let installed_sha = installed
        .git_sha
        .as_deref()
        .map(str::trim)
        .filter(|sha| !sha.is_empty());
    let release_url = validated_release_url(&newest.html_url, &newest.tag_name);
    if installed_sha.is_some_and(|sha| sha_matches(sha, newest_sha)) {
        return UpdateOutcome::UpToDate {
            latest_version: newest.tag_name.clone(),
            channel: ReleaseChannel::Develop,
            release_url: Some(release_url),
        };
    }

    let installed_on_older_release = installed_sha.is_some_and(|sha| {
        releases.iter().any(|release| {
            !release.draft
                && parse_develop_tag_sha(&release.tag_name)
                    .is_some_and(|tag_sha| sha_matches(sha, tag_sha))
        })
    });

    if installed_on_older_release {
        let (download_url, asset_name, availability) =
            asset_fields(matching_asset(newest, platform));
        return UpdateOutcome::UpdateAvailable(AvailableUpdate {
            installed_version: installed.display_version(),
            available_version: newest.tag_name.clone(),
            tag_name: newest.tag_name.clone(),
            channel: ReleaseChannel::Develop,
            release_url,
            download_url,
            asset_name,
            availability,
            published_at: newest.published_at.clone(),
        });
    }

    let reason = match installed_sha {
        Some(_) => format!(
            "Installed commit is not among published develop prereleases; latest is {}",
            newest.tag_name
        ),
        None => format!(
            "This develop build has no git SHA to compare; latest published prerelease is {}",
            newest.tag_name
        ),
    };
    UpdateOutcome::CannotCompare {
        installed_version: installed.display_version(),
        latest_version: Some(newest.tag_name.clone()),
        channel: ReleaseChannel::Develop,
        release_url: Some(release_url),
        reason,
    }
}

fn evaluate_development(
    installed: &InstalledBuild,
    releases: &[GitHubRelease],
    platform: TargetPlatform,
) -> UpdateOutcome {
    let stable_release = newest_stable_release(releases);
    let installed_semver = installed.semver();
    if let (Some(installed_semver), Some((semver, release))) = (&installed_semver, &stable_release)
        && semver.cmp(installed_semver) == Ordering::Greater
    {
        return UpdateOutcome::UpdateAvailable(stable_available_update(
            installed, semver, release, platform,
        ));
    }

    let latest_develop = newest_develop_release(releases);
    let (latest_version, channel, release_url) = if let Some((semver, release)) = &stable_release {
        (
            Some(format!("v{semver}")),
            ReleaseChannel::Stable,
            Some(validated_release_url(&release.html_url, &release.tag_name)),
        )
    } else if let Some((release, _)) = latest_develop {
        (
            Some(release.tag_name.clone()),
            ReleaseChannel::Develop,
            Some(validated_release_url(&release.html_url, &release.tag_name)),
        )
    } else {
        (None, installed.channel(), None)
    };

    UpdateOutcome::CannotCompare {
        installed_version: installed.display_version(),
        latest_version,
        channel,
        release_url,
        reason: "Development builds use feature branches or untagged commits and cannot be compared with published releases".to_string(),
    }
}

fn stable_available_update(
    installed: &InstalledBuild,
    semver: &SemVer,
    release: &GitHubRelease,
    platform: TargetPlatform,
) -> AvailableUpdate {
    channel_available_update(installed, semver, release, ReleaseChannel::Stable, platform)
}

fn channel_available_update(
    installed: &InstalledBuild,
    semver: &SemVer,
    release: &GitHubRelease,
    channel: ReleaseChannel,
    platform: TargetPlatform,
) -> AvailableUpdate {
    let (download_url, asset_name, availability) = asset_fields(matching_asset(release, platform));
    let available_version = match channel {
        ReleaseChannel::Rc => rc_channel_version_label(semver),
        _ => format!("v{semver}"),
    };
    AvailableUpdate {
        installed_version: installed.display_version(),
        available_version,
        tag_name: release.tag_name.clone(),
        channel,
        release_url: validated_release_url(&release.html_url, &release.tag_name),
        download_url,
        asset_name,
        availability,
        published_at: release.published_at.clone(),
    }
}

fn asset_fields(
    asset: Option<&GitHubAsset>,
) -> (Option<String>, Option<String>, ReleaseAvailability) {
    match asset {
        Some(asset) => (
            Some(asset.browser_download_url.clone()),
            Some(asset.name.clone()),
            ReleaseAvailability::DownloadableRelease,
        ),
        None => (None, None, ReleaseAvailability::ReleaseWithoutBinary),
    }
}

fn matching_asset(release: &GitHubRelease, platform: TargetPlatform) -> Option<&GitHubAsset> {
    select_asset_with(&release.assets, platform, |asset| {
        is_trusted_release_url(&asset.browser_download_url)
    })
}

fn newest_stable_release(releases: &[GitHubRelease]) -> Option<(SemVer, &GitHubRelease)> {
    releases
        .iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| {
            let semver = parse_official_version_tag(&release.tag_name)?;
            semver.prerelease.is_empty().then_some((semver, release))
        })
        .max_by(|(left, left_release), (right, right_release)| {
            left.cmp(right).then_with(|| {
                published_sort_key(left_release).cmp(&published_sort_key(right_release))
            })
        })
}

fn newest_rc_channel_release(releases: &[GitHubRelease]) -> Option<(SemVer, &GitHubRelease)> {
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let semver = parse_official_version_tag(&release.tag_name)?;
            let supported = if semver.prerelease.is_empty() {
                !release.prerelease
            } else {
                release.prerelease && is_rc_prerelease(&semver)
            };
            supported.then_some((semver, release))
        })
        .max_by(|(left, left_release), (right, right_release)| {
            compare_rc_channel_versions(left, right).then_with(|| {
                published_sort_key(left_release).cmp(&published_sort_key(right_release))
            })
        })
}

fn newest_develop_release(releases: &[GitHubRelease]) -> Option<(&GitHubRelease, &str)> {
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let sha = parse_develop_tag_sha(&release.tag_name)?;
            Some((release, sha))
        })
        .max_by(|(left, _), (right, _)| published_sort_key(left).cmp(&published_sort_key(right)))
}

fn published_sort_key(release: &GitHubRelease) -> i64 {
    release
        .published_at
        .as_deref()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.timestamp_millis())
        .unwrap_or(i64::MIN)
}

fn parse_stable_tag_semver(tag: &str) -> Option<SemVer> {
    let semver = parse_official_version_tag(tag)?;
    semver.prerelease.is_empty().then_some(semver)
}

fn parse_official_version_tag(tag: &str) -> Option<SemVer> {
    let trimmed = tag.trim();
    if trimmed.starts_with("develop-") {
        return None;
    }
    SemVer::parse(trimmed)
}

fn sha_matches(installed_sha: &str, tag_sha: &str) -> bool {
    let installed = installed_sha.trim().to_ascii_lowercase();
    let tag = tag_sha.trim().to_ascii_lowercase();
    !installed.is_empty()
        && !tag.is_empty()
        && (installed.starts_with(&tag) || tag.starts_with(&installed))
}

pub async fn check_for_updates(
    installed: InstalledBuild,
    platform: TargetPlatform,
    proxy: Option<exchange::proxy::Proxy>,
    cached: CachedReleaseSnapshot,
) -> Result<CheckResponse, UpdateCheckError> {
    check_for_updates_with_base(OFFICIAL_GITHUB_API_BASE, installed, platform, proxy, cached).await
}

pub async fn check_for_updates_with_base(
    base: &str,
    installed: InstalledBuild,
    platform: TargetPlatform,
    proxy: Option<exchange::proxy::Proxy>,
    cached: CachedReleaseSnapshot,
) -> Result<CheckResponse, UpdateCheckError> {
    let builder = reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .user_agent(format!("flowdepth/{APP_VERSION}"));
    let client = exchange::adapter::proxy::try_apply_proxy(builder, proxy.as_ref())
        .build()
        .map_err(|error| {
            UpdateCheckError::Offline(format!("Could not create HTTP client: {error}"))
        })?;

    let base = base.trim_end_matches('/');
    let releases_url = format!("{base}/releases?per_page=20");
    let releases_response = fetch_github_json::<Vec<GitHubRelease>>(
        &client,
        &releases_url,
        cached.releases_etag.as_deref(),
    )
    .await?;

    let mut snapshot = cached;
    if let Some(releases) = releases_response.value {
        snapshot.releases = releases;
        snapshot.releases_etag = releases_response.etag;
    }

    let mut outcome = evaluate_update(&installed, &snapshot.releases, &[], platform);
    let wants_tags = installed.channel() == ReleaseChannel::Stable
        && matches!(&outcome, UpdateOutcome::UpToDate { .. });
    if wants_tags {
        let tags_url = format!("{base}/tags?per_page=20");
        let tags_response =
            fetch_github_json::<Vec<GitHubTag>>(&client, &tags_url, snapshot.tags_etag.as_deref())
                .await?;
        if let Some(tags) = tags_response.value {
            snapshot.tags = tags;
            snapshot.tags_etag = tags_response.etag;
        }
        outcome = evaluate_update(&installed, &snapshot.releases, &snapshot.tags, platform);
    }

    Ok(CheckResponse {
        outcome,
        snapshot,
        checked_at: chrono::Utc::now(),
    })
}

struct FetchedJson<T> {
    value: Option<T>,
    etag: Option<String>,
}

async fn fetch_github_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    etag: Option<&str>,
) -> Result<FetchedJson<T>, UpdateCheckError> {
    let mut request = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json");
    if let Some(etag) = etag {
        request = request.header(reqwest::header::IF_NONE_MATCH, etag);
    }
    let response = request
        .send()
        .await
        .map_err(|error| UpdateCheckError::Offline(format!("Request failed: {error}")))?;

    let status = response.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(FetchedJson {
            value: None,
            etag: etag.map(str::to_string),
        });
    }

    let response_etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    if matches!(status.as_u16(), 403 | 429) {
        let remaining_zero = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            == Some("0");
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || remaining_zero {
            let retry_after_epoch_secs = response
                .headers()
                .get("x-ratelimit-reset")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<i64>().ok());
            let body = response.text().await.unwrap_or_default();
            let message = extract_error_message(&body, "GitHub API rate limit exceeded");
            return Err(UpdateCheckError::RateLimited {
                retry_after_epoch_secs,
                message,
            });
        }
    }

    if !status.is_success() {
        let fallback = status.to_string();
        let body = response.text().await.unwrap_or_default();
        let message = extract_error_message(&body, &fallback);
        return Err(UpdateCheckError::Http {
            status: status.as_u16(),
            message,
        });
    }

    let body = response.bytes().await.map_err(|error| {
        UpdateCheckError::Offline(format!("Failed to read GitHub response: {error}"))
    })?;
    let value = serde_json::from_slice::<T>(&body)
        .map_err(|error| UpdateCheckError::Parse(format!("Invalid GitHub API JSON: {error}")))?;
    Ok(FetchedJson {
        value: Some(value),
        etag: response_etag,
    })
}

fn extract_error_message(body: &str, fallback: &str) -> String {
    let message = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("message")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            let trimmed = body.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
        .unwrap_or_else(|| fallback.to_string());
    truncate_message(&message)
}

fn truncate_message(message: &str) -> String {
    let trimmed = message.trim();
    if trimmed.chars().count() <= 300 {
        trimmed.to_string()
    } else {
        let truncated: String = trimmed.chars().take(300).collect();
        format!("{truncated}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stable_build(version: &str) -> InstalledBuild {
        InstalledBuild {
            app_version: version.to_string(),
            git_sha: None,
            git_branch: None,
            is_release_tag: true,
            is_official_release: true,
        }
    }

    fn rc_build(version: &str) -> InstalledBuild {
        InstalledBuild {
            app_version: version.to_string(),
            git_sha: Some("abcdef1234567".to_string()),
            git_branch: Some("HEAD".to_string()),
            is_release_tag: true,
            is_official_release: true,
        }
    }

    fn untagged_official_build(version: &str) -> InstalledBuild {
        InstalledBuild {
            app_version: version.to_string(),
            git_sha: Some("abcdef1234567".to_string()),
            git_branch: Some("main".to_string()),
            is_release_tag: false,
            is_official_release: true,
        }
    }

    fn develop_build(version: &str, sha: Option<&str>) -> InstalledBuild {
        InstalledBuild {
            app_version: version.to_string(),
            git_sha: sha.map(str::to_string),
            git_branch: Some("develop".to_string()),
            is_release_tag: false,
            is_official_release: false,
        }
    }

    fn development_build(version: &str) -> InstalledBuild {
        InstalledBuild {
            app_version: version.to_string(),
            git_sha: Some("1234567".to_string()),
            git_branch: Some("feature/update".to_string()),
            is_release_tag: false,
            is_official_release: false,
        }
    }

    fn asset(name: &str) -> GitHubAsset {
        GitHubAsset {
            name: name.to_string(),
            browser_download_url: format!(
                "https://github.com/Niketion/flowdepth/releases/download/develop-abc1234/{name}"
            ),
        }
    }

    fn release(
        tag: &str,
        draft: bool,
        prerelease: bool,
        published_at: &str,
        assets: &[&str],
    ) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.to_string(),
            name: Some(tag.to_string()),
            draft,
            prerelease,
            html_url: format!("https://github.com/Niketion/flowdepth/releases/tag/{tag}"),
            published_at: Some(published_at.to_string()),
            assets: assets
                .iter()
                .map(|name| GitHubAsset {
                    name: (*name).to_string(),
                    browser_download_url: format!(
                        "https://github.com/Niketion/flowdepth/releases/download/{tag}/{name}"
                    ),
                })
                .collect(),
        }
    }

    fn tag(name: &str) -> GitHubTag {
        GitHubTag {
            name: name.to_string(),
        }
    }

    fn http_response(status_line: &str, extra_headers: &[(&str, &str)], body: &str) -> String {
        let mut response = format!("HTTP/1.1 {status_line}\r\n");
        for (name, value) in extra_headers {
            response.push_str(&format!("{name}: {value}\r\n"));
        }
        response.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ));
        response
    }

    fn mock_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let base = format!(
            "http://{}",
            listener.local_addr().expect("mock server local addr")
        );
        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let (mut stream, _) = listener.accept().expect("accept connection");
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("set read timeout");
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let count =
                        std::io::Read::read(&mut stream, &mut buffer).expect("read request");
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                requests.push(String::from_utf8_lossy(&request).to_string());
                std::io::Write::write_all(&mut stream, response.as_bytes())
                    .expect("write response");
                std::io::Write::flush(&mut stream).expect("flush response");
            }
            requests
        });
        (base, handle)
    }

    #[test]
    fn semver_parsing_and_ordering_follow_semver_precedence() {
        let parse = |value| SemVer::parse(value).expect("valid semver");
        let v0_8_10 = parse("v0.8.10");
        let v0_9_0 = parse("v0.9.0");
        let v0_9_1 = parse("v0.9.1");
        let v0_10_0 = parse("v0.10.0");
        assert!(v0_8_10 < v0_9_0);
        assert!(v0_9_0 < v0_9_1);
        assert!(v0_9_1 < v0_10_0);

        let beta2 = parse("v0.9.0-beta.2");
        let beta10 = parse("v0.9.0-beta.10");
        assert!(beta2 < beta10);
        assert!(beta10 < v0_9_0);
        assert!(parse("1.0.0-alpha") > parse("1.0.0-1"));
        assert_eq!(parse("V1.2.3+build.9"), parse("1.2.3"));
        assert_eq!(parse("1.2.3-rc.1+meta"), parse("1.2.3-rc.1"));
        assert!(SemVer::parse("1.2").is_none());
        assert!(SemVer::parse("1.2.3-").is_none());
        assert!(SemVer::parse("not-a-version").is_none());
    }

    #[test]
    fn channel_classification_distinguishes_official_rc_stable_and_local_builds() {
        let rc = rc_build("1.0.0-rc1");
        assert_eq!(rc.channel(), ReleaseChannel::Rc);
        assert_eq!(rc.display_version(), "v1.0.0-rc1");
        assert_eq!(ReleaseChannel::Rc.label(), "RC (Prerelease)");

        let dotted_rc = rc_build("1.0.0-rc.1");
        assert_eq!(dotted_rc.channel(), ReleaseChannel::Rc);
        assert_eq!(dotted_rc.display_version(), "v1.0.0-rc1");

        let stable = stable_build("1.0.0");
        assert_eq!(stable.channel(), ReleaseChannel::Stable);
        assert_eq!(stable.display_version(), "v1.0.0");

        let untagged_rc = untagged_official_build("1.0.0-rc1");
        assert!(!untagged_rc.is_release_tag);
        assert_eq!(untagged_rc.channel(), ReleaseChannel::Rc);
        assert_eq!(untagged_rc.display_version(), "v1.0.0-rc1");

        let untagged_stable = untagged_official_build("1.0.0");
        assert!(!untagged_stable.is_release_tag);
        assert_eq!(untagged_stable.channel(), ReleaseChannel::Stable);
        assert_eq!(untagged_stable.display_version(), "v1.0.0");

        let local_develop = develop_build("1.0.0-rc1", Some("abcdef1234567"));
        assert_eq!(local_develop.channel(), ReleaseChannel::Develop);
        assert_eq!(
            local_develop.display_version(),
            "v1.0.0-rc1-develop (abcdef1)"
        );

        let legacy_develop_artifact = develop_build("0.8.10", Some("abc1234"));
        assert_eq!(legacy_develop_artifact.channel(), ReleaseChannel::Develop);

        let local_tagged = InstalledBuild {
            app_version: "1.0.0-rc1".to_string(),
            git_sha: Some("abcdef1".to_string()),
            git_branch: Some("feature/rc".to_string()),
            is_release_tag: true,
            is_official_release: false,
        };
        assert_eq!(local_tagged.channel(), ReleaseChannel::Development);
        assert_eq!(
            local_tagged.display_version(),
            "v1.0.0-rc1-dev (feature/rc @ abcdef1)"
        );

        let local_tagged_develop = InstalledBuild {
            git_branch: Some("develop".to_string()),
            ..local_tagged
        };
        assert_eq!(local_tagged_develop.channel(), ReleaseChannel::Develop);
        assert_ne!(local_tagged_develop.channel(), ReleaseChannel::Rc);
    }

    #[test]
    fn rc_versions_accept_rc1_and_rc_dot_1_and_order_numerically() {
        let parse = |value| SemVer::parse(value).expect("valid semver");
        assert_eq!(rc_number(&parse("1.0.0-rc1")), Some(1));
        assert_eq!(rc_number(&parse("v1.0.0-rc.1")), Some(1));
        assert_eq!(rc_number(&parse("1.0.0-rc10")), Some(10));
        assert_eq!(rc_number(&parse("1.0.0-rc.10")), Some(10));
        assert_eq!(rc_number(&parse("1.0.0")), None);
        assert_eq!(rc_number(&parse("1.0.0-beta.1")), None);
        assert_eq!(rc_number(&parse("1.0.0-rc")), None);
        assert_eq!(rc_number(&parse("1.0.0-rcx")), None);

        let rc1 = parse("1.0.0-rc1");
        let rc_dot_1 = parse("1.0.0-rc.1");
        let rc2 = parse("1.0.0-rc2");
        let rc10 = parse("1.0.0-rc10");
        let stable = parse("1.0.0");
        assert_eq!(
            compare_rc_channel_versions(&rc1, &rc_dot_1),
            Ordering::Equal
        );
        assert_eq!(compare_rc_channel_versions(&rc2, &rc1), Ordering::Greater);
        assert_eq!(compare_rc_channel_versions(&rc10, &rc2), Ordering::Greater);
        assert_eq!(
            compare_rc_channel_versions(&stable, &rc10),
            Ordering::Greater
        );
        assert_eq!(compare_rc_channel_versions(&rc10, &stable), Ordering::Less);

        // General SemVer ordering is intentionally unchanged.
        assert!(parse("1.0.0-rc10") < parse("1.0.0-rc2"));
    }

    #[test]
    fn stable_channel_ignores_rc_and_legacy_develop_releases_and_tags() {
        let installed = stable_build("1.0.0");
        let releases = vec![
            release(
                "v1.1.0-rc2",
                false,
                true,
                "2027-01-02T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.1.0-rc10",
                false,
                true,
                "2027-01-02T01:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-abc1234",
                false,
                true,
                "2027-01-02T02:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-1.2.0",
                false,
                false,
                "2027-01-02T03:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release("v1.0.0", false, false, "2027-01-01T00:00:00Z", &[]),
        ];
        let tags = vec![
            tag("v1.1.0-rc.10"),
            tag("v1.1.0-rc10"),
            tag("develop-abc1234"),
            tag("v1.0.0"),
        ];
        let outcome = evaluate_update(&installed, &releases, &tags, TargetPlatform::WindowsX64);
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v1.0.0".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: Some(
                    "https://github.com/Niketion/flowdepth/releases/tag/v1.0.0".to_string()
                ),
            }
        );

        let only_rc = vec![release(
            "v1.1.0-rc10",
            false,
            true,
            "2027-01-02T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let outcome = evaluate_update(
            &stable_build("0.9.0"),
            &only_rc,
            &[tag("v1.1.0-rc.10")],
            TargetPlatform::WindowsX64,
        );
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v0.9.0".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: None,
            }
        );
    }

    #[test]
    fn untagged_official_workflow_artifacts_use_release_channels() {
        let installed_rc = untagged_official_build("1.0.0-rc2");
        let rc_releases = vec![release(
            "v1.0.0-rc10",
            false,
            true,
            "2027-01-02T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let outcome = evaluate_update(&installed_rc, &rc_releases, &[], TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected rc update for untagged official build");
        };
        assert_eq!(update.installed_version, "v1.0.0-rc2");
        assert_eq!(update.channel, ReleaseChannel::Rc);
        assert_eq!(update.available_version, "v1.0.0-rc10");
        assert_eq!(
            update.availability,
            ReleaseAvailability::DownloadableRelease
        );

        let installed_stable = untagged_official_build("1.0.0");
        let stable_releases = vec![release(
            "v1.1.0",
            false,
            false,
            "2027-01-03T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let outcome = evaluate_update(
            &installed_stable,
            &stable_releases,
            &[],
            TargetPlatform::WindowsX64,
        );
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected stable update for untagged official build");
        };
        assert_eq!(update.installed_version, "v1.0.0");
        assert_eq!(update.channel, ReleaseChannel::Stable);
        assert_eq!(update.available_version, "v1.1.0");
    }

    #[test]
    fn rc_channel_requires_github_prerelease_flag_and_supported_rc_version() {
        let installed = untagged_official_build("1.0.0-rc2");
        let unsupported = vec![
            release(
                "v1.0.0-rc10",
                false,
                false,
                "2027-01-02T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0",
                false,
                true,
                "2027-01-03T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0-beta.10",
                false,
                true,
                "2027-01-04T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
        ];
        let outcome = evaluate_update(&installed, &unsupported, &[], TargetPlatform::WindowsX64);
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v1.0.0-rc2".to_string(),
                channel: ReleaseChannel::Rc,
                release_url: None,
            }
        );

        let supported = vec![release(
            "v1.0.0-rc.10",
            false,
            true,
            "2027-01-05T00:00:00Z",
            &[],
        )];
        let outcome = evaluate_update(&installed, &supported, &[], TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected supported rc update");
        };
        assert_eq!(update.channel, ReleaseChannel::Rc);
        assert_eq!(update.available_version, "v1.0.0-rc10");
        assert_eq!(update.tag_name, "v1.0.0-rc.10");

        let stable = untagged_official_build("0.9.0");
        let stable_versioned_prerelease = vec![release(
            "v1.0.0",
            false,
            true,
            "2027-01-03T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let outcome = evaluate_update(
            &stable,
            &stable_versioned_prerelease,
            &[],
            TargetPlatform::WindowsX64,
        );
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v0.9.0".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: None,
            }
        );
    }

    #[test]
    fn rc_channel_offers_newer_rc_and_stable_final_releases() {
        let installed = rc_build("1.0.0-rc2");
        let releases = vec![
            release(
                "v1.0.0-rc1",
                false,
                true,
                "2027-01-01T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0-rc10",
                false,
                true,
                "2027-01-02T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0-rc20",
                true,
                true,
                "2027-01-03T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-abc1234",
                false,
                true,
                "2027-01-03T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release("v0.9.0", false, false, "2026-12-01T00:00:00Z", &[]),
        ];
        let outcome = evaluate_update(
            &installed,
            &releases,
            &[tag("v1.0.0-rc99")],
            TargetPlatform::WindowsX64,
        );
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected rc update");
        };
        assert_eq!(update.channel, ReleaseChannel::Rc);
        assert_eq!(update.available_version, "v1.0.0-rc10");
        assert_eq!(update.tag_name, "v1.0.0-rc10");
        assert_eq!(
            update.availability,
            ReleaseAvailability::DownloadableRelease
        );
        assert_eq!(
            update.asset_name.as_deref(),
            Some("flowsurface-x86_64-windows.zip")
        );
        assert!(update.download_url.as_deref().is_some_and(|url| {
            url.starts_with("https://github.com/Niketion/flowdepth/releases/download/")
        }));
        assert_eq!(
            update.release_url,
            "https://github.com/Niketion/flowdepth/releases/tag/v1.0.0-rc10"
        );

        let mut with_stable = releases.clone();
        with_stable.push(release(
            "v1.0.0",
            false,
            false,
            "2027-01-04T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        ));
        let outcome = evaluate_update(&installed, &with_stable, &[], TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected stable final update for rc build");
        };
        assert_eq!(update.channel, ReleaseChannel::Stable);
        assert_eq!(update.available_version, "v1.0.0");
        assert_eq!(update.tag_name, "v1.0.0");
    }

    #[test]
    fn rc_channel_never_downgrades_and_normalizes_rc1_forms() {
        let installed = rc_build("1.0.0-rc10");
        let older_releases = vec![
            release(
                "v1.0.0-rc2",
                false,
                true,
                "2027-01-01T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0-rc.9",
                false,
                true,
                "2027-01-02T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v1.0.0-rc20",
                true,
                true,
                "2027-01-03T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-abc1234",
                false,
                true,
                "2027-01-04T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release("v0.9.0", false, false, "2026-12-01T00:00:00Z", &[]),
        ];
        let outcome = evaluate_update(&installed, &older_releases, &[], TargetPlatform::WindowsX64);
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v1.0.0-rc10".to_string(),
                channel: ReleaseChannel::Rc,
                release_url: None,
            }
        );

        let equivalent_release = vec![release(
            "v1.0.0-rc.10",
            false,
            true,
            "2027-01-05T00:00:00Z",
            &[],
        )];
        let outcome = evaluate_update(
            &installed,
            &equivalent_release,
            &[],
            TargetPlatform::WindowsX64,
        );
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v1.0.0-rc10".to_string(),
                channel: ReleaseChannel::Rc,
                release_url: Some(
                    "https://github.com/Niketion/flowdepth/releases/tag/v1.0.0-rc.10".to_string()
                ),
            }
        );

        let canonical_update = vec![release(
            "v1.0.0-rc.3",
            false,
            true,
            "2027-01-06T00:00:00Z",
            &[],
        )];
        let outcome = evaluate_update(
            &rc_build("1.0.0-rc.2"),
            &canonical_update,
            &[],
            TargetPlatform::WindowsX64,
        );
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected rc update");
        };
        assert_eq!(update.channel, ReleaseChannel::Rc);
        assert_eq!(update.available_version, "v1.0.0-rc3");
        assert_eq!(update.tag_name, "v1.0.0-rc.3");
        assert_eq!(
            update.availability,
            ReleaseAvailability::ReleaseWithoutBinary
        );

        let outcome = evaluate_update(
            &rc_build("1.0.0-rc.1"),
            &[],
            &[],
            TargetPlatform::WindowsX64,
        );
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v1.0.0-rc1".to_string(),
                channel: ReleaseChannel::Rc,
                release_url: None,
            }
        );
    }

    #[test]
    fn develop_tags_require_a_seven_character_hex_suffix() {
        assert_eq!(parse_develop_tag_sha("develop-abc1234"), Some("abc1234"));
        assert_eq!(
            parse_develop_tag_sha("develop-ABCDEF012"),
            Some("ABCDEF012")
        );
        assert_eq!(parse_develop_tag_sha("develop-abc123"), None);
        assert_eq!(parse_develop_tag_sha("develop-abc123x"), None);
        assert_eq!(parse_develop_tag_sha("v0.9.1"), None);
        assert_eq!(parse_develop_tag_sha("other-abc1234"), None);
    }

    #[test]
    fn platform_asset_selection_prefers_matching_os_and_ignores_signatures() {
        let assets = vec![
            asset("flowsurface-x86_64-windows.zip.sha256"),
            asset("flowsurface-x86_64-windows.zip"),
            asset("flowsurface-universal-macos.tar.gz"),
            asset("flowsurface-universal-macos.tar.gz.sig"),
            asset("flowsurface-x86_64-linux.tar.gz"),
            asset("flowsurface-x86_64-linux.tar.gz.asc"),
        ];
        assert_eq!(
            select_platform_asset(&assets, TargetPlatform::WindowsX64)
                .map(|asset| asset.name.as_str()),
            Some("flowsurface-x86_64-windows.zip")
        );
        assert_eq!(
            select_platform_asset(&assets, TargetPlatform::MacOsUniversal)
                .map(|asset| asset.name.as_str()),
            Some("flowsurface-universal-macos.tar.gz")
        );
        assert_eq!(
            select_platform_asset(&assets, TargetPlatform::LinuxX64)
                .map(|asset| asset.name.as_str()),
            Some("flowsurface-x86_64-linux.tar.gz")
        );

        let only_signature = vec![asset("flowsurface-x86_64-windows.zip.sha256")];
        assert!(select_platform_asset(&only_signature, TargetPlatform::WindowsX64).is_none());

        let appimage = vec![asset("flowsurface-x86_64-linux.AppImage")];
        assert_eq!(
            select_platform_asset(&appimage, TargetPlatform::LinuxX64)
                .map(|asset| asset.name.as_str()),
            Some("flowsurface-x86_64-linux.AppImage")
        );
    }

    #[test]
    fn stable_build_reports_newer_downloadable_release_for_each_platform() {
        let installed = stable_build("0.8.10");
        let releases = vec![release(
            "v0.9.0",
            false,
            false,
            "2026-12-29T00:00:00Z",
            &[
                "flowsurface-x86_64-windows.zip",
                "flowsurface-universal-macos.tar.gz",
                "flowsurface-x86_64-linux.tar.gz",
            ],
        )];
        for (platform, expected_asset) in [
            (TargetPlatform::WindowsX64, "flowsurface-x86_64-windows.zip"),
            (
                TargetPlatform::MacOsUniversal,
                "flowsurface-universal-macos.tar.gz",
            ),
            (TargetPlatform::LinuxX64, "flowsurface-x86_64-linux.tar.gz"),
        ] {
            let outcome = evaluate_update(&installed, &releases, &[], platform);
            let UpdateOutcome::UpdateAvailable(update) = outcome else {
                panic!("expected update available");
            };
            assert_eq!(update.channel, ReleaseChannel::Stable);
            assert_eq!(update.available_version, "v0.9.0");
            assert_eq!(update.tag_name, "v0.9.0");
            assert_eq!(
                update.availability,
                ReleaseAvailability::DownloadableRelease
            );
            assert_eq!(update.asset_name.as_deref(), Some(expected_asset));
            assert!(update.download_url.as_deref().is_some_and(|url| {
                url.starts_with("https://github.com/Niketion/flowdepth/releases/download/")
            }));
            assert!(
                update
                    .release_url
                    .starts_with("https://github.com/Niketion/flowdepth/")
            );
        }

        let without_binary = vec![release("v0.9.0", false, false, "2026-12-29T00:00:00Z", &[])];
        let outcome = evaluate_update(&installed, &without_binary, &[], TargetPlatform::LinuxX64);
        assert!(matches!(
            outcome,
            UpdateOutcome::UpdateAvailable(AvailableUpdate {
                availability: ReleaseAvailability::ReleaseWithoutBinary,
                download_url: None,
                asset_name: None,
                ..
            })
        ));
    }

    #[test]
    fn stable_build_is_up_to_date_and_ignores_drafts_and_prereleases() {
        let installed = stable_build("0.8.10");
        let releases = vec![
            release(
                "v0.10.0",
                true,
                false,
                "2026-12-30T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v0.11.0",
                false,
                true,
                "2026-12-30T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v0.12.0-beta.1",
                false,
                false,
                "2026-12-30T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-abc1234",
                false,
                true,
                "2026-12-30T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "v0.8.10",
                false,
                false,
                "2026-12-01T00:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
        ];
        let tags = vec![tag("develop-abc1234"), tag("v0.8.10"), tag("v0.8.10-rc.1")];
        let outcome = evaluate_update(&installed, &releases, &tags, TargetPlatform::WindowsX64);
        assert_eq!(
            outcome,
            UpdateOutcome::UpToDate {
                latest_version: "v0.8.10".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: Some(
                    "https://github.com/Niketion/flowdepth/releases/tag/v0.8.10".to_string()
                ),
            }
        );
    }

    #[test]
    fn stable_build_falls_back_to_source_only_tag_without_download_url() {
        let installed = stable_build("0.8.10");
        let releases = vec![release(
            "v0.8.10",
            false,
            false,
            "2026-12-01T00:00:00Z",
            &[],
        )];
        let tags = vec![
            tag("v0.8.10"),
            tag("v0.9.0"),
            tag("v0.9.1"),
            tag("v0.10.0-rc.1"),
            tag("develop-abcdef1"),
        ];
        let outcome = evaluate_update(&installed, &releases, &tags, TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected update available");
        };
        assert_eq!(update.channel, ReleaseChannel::Stable);
        assert_eq!(update.available_version, "v0.9.1");
        assert_eq!(update.tag_name, "v0.9.1");
        assert_eq!(update.availability, ReleaseAvailability::SourceTagOnly);
        assert_eq!(update.download_url, None);
        assert_eq!(update.asset_name, None);
        assert_eq!(
            update.release_url,
            "https://github.com/Niketion/flowdepth/releases/tag/v0.9.1"
        );
    }

    #[test]
    fn develop_build_compares_published_prerelease_by_sha() {
        let releases = vec![
            release(
                "develop-bbbbbbb",
                false,
                true,
                "2026-12-29T10:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-aaaaaaa",
                false,
                true,
                "2026-12-28T10:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
            release(
                "develop-ccccccc",
                true,
                true,
                "2026-12-30T10:00:00Z",
                &["flowsurface-x86_64-windows.zip"],
            ),
        ];

        let up_to_date = evaluate_update(
            &develop_build("0.8.10", Some("BBBBBBB111111111111111111111111111111111")),
            &releases,
            &[],
            TargetPlatform::WindowsX64,
        );
        assert_eq!(
            up_to_date,
            UpdateOutcome::UpToDate {
                latest_version: "develop-bbbbbbb".to_string(),
                channel: ReleaseChannel::Develop,
                release_url: Some(
                    "https://github.com/Niketion/flowdepth/releases/tag/develop-bbbbbbb"
                        .to_string()
                ),
            }
        );

        let behind = evaluate_update(
            &develop_build("0.8.10", Some("aaaaaaa222222222222222222222222222222222")),
            &releases,
            &[],
            TargetPlatform::WindowsX64,
        );
        let UpdateOutcome::UpdateAvailable(update) = behind else {
            panic!("expected update available");
        };
        assert_eq!(update.channel, ReleaseChannel::Develop);
        assert_eq!(update.available_version, "develop-bbbbbbb");
        assert_eq!(update.tag_name, "develop-bbbbbbb");
        assert_eq!(
            update.availability,
            ReleaseAvailability::DownloadableRelease
        );
        assert_eq!(
            update.asset_name.as_deref(),
            Some("flowsurface-x86_64-windows.zip")
        );
        assert!(update.download_url.is_some());

        let ahead = evaluate_update(
            &develop_build("0.8.10", Some("ddddddd333333333333333333333333333333333")),
            &releases,
            &[],
            TargetPlatform::WindowsX64,
        );
        assert!(matches!(
            ahead,
            UpdateOutcome::CannotCompare {
                channel: ReleaseChannel::Develop,
                latest_version: Some(ref version),
                release_url: Some(_),
                ..
            } if version == "develop-bbbbbbb"
        ));

        let missing_sha = evaluate_update(
            &develop_build("0.8.10", None),
            &releases,
            &[],
            TargetPlatform::WindowsX64,
        );
        assert!(matches!(
            missing_sha,
            UpdateOutcome::CannotCompare {
                channel: ReleaseChannel::Develop,
                latest_version: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn develop_build_prefers_newer_stable_release() {
        let releases = vec![
            release(
                "v0.9.0",
                false,
                false,
                "2026-12-29T10:00:00Z",
                &["flowsurface-x86_64-linux.tar.gz"],
            ),
            release(
                "develop-bbbbbbb",
                false,
                true,
                "2026-12-30T10:00:00Z",
                &["flowsurface-x86_64-linux.tar.gz"],
            ),
        ];
        let outcome = evaluate_update(
            &develop_build("0.8.10", Some("bbbbbbb")),
            &releases,
            &[],
            TargetPlatform::LinuxX64,
        );
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected stable update for develop build");
        };
        assert_eq!(update.channel, ReleaseChannel::Stable);
        assert_eq!(update.available_version, "v0.9.0");
        assert_eq!(
            update.availability,
            ReleaseAvailability::DownloadableRelease
        );
    }

    #[test]
    fn development_build_reports_cannot_compare_unless_newer_stable_exists() {
        let installed = development_build("0.8.10");
        let same_release = vec![
            release("v0.8.10", false, false, "2026-12-01T00:00:00Z", &[]),
            release("develop-bbbbbbb", false, true, "2026-12-30T10:00:00Z", &[]),
        ];
        let cannot_compare =
            evaluate_update(&installed, &same_release, &[], TargetPlatform::WindowsX64);
        assert!(matches!(
            cannot_compare,
            UpdateOutcome::CannotCompare {
                channel: ReleaseChannel::Stable,
                latest_version: Some(ref version),
                ..
            } if version == "v0.8.10"
        ));

        let newer_release = vec![release("v0.9.0", false, false, "2026-12-29T10:00:00Z", &[])];
        let outcome = evaluate_update(&installed, &newer_release, &[], TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected stable update for development build");
        };
        assert_eq!(update.channel, ReleaseChannel::Stable);
        assert_eq!(
            update.availability,
            ReleaseAvailability::ReleaseWithoutBinary
        );
    }

    #[test]
    fn untrusted_release_and_download_urls_are_rejected() {
        let installed = stable_build("0.8.10");
        let mut malicious = release(
            "v0.9.0",
            false,
            false,
            "2026-12-29T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        );
        malicious.html_url = "https://evil.example/release".to_string();
        malicious.assets[0].browser_download_url = "https://evil.example/app.zip".to_string();
        let outcome = evaluate_update(&installed, &[malicious], &[], TargetPlatform::WindowsX64);
        let UpdateOutcome::UpdateAvailable(update) = outcome else {
            panic!("expected update available");
        };
        assert_eq!(
            update.release_url,
            "https://github.com/Niketion/flowdepth/releases/tag/v0.9.0"
        );
        assert_eq!(update.download_url, None);
        assert_eq!(
            update.availability,
            ReleaseAvailability::ReleaseWithoutBinary
        );
    }

    #[test]
    fn mocked_http_fetches_releases_and_reuses_etag_on_not_modified() {
        let releases = vec![release(
            "v0.9.0",
            false,
            false,
            "2026-12-29T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let body = serde_json::to_string(&releases).expect("serialize releases");
        let (base, server) = mock_server(vec![
            http_response("200 OK", &[("ETag", "\"release-v1\"")], &body),
            http_response("304 Not Modified", &[("ETag", "\"release-v1\"")], ""),
        ]);
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let installed = stable_build("0.8.10");
        let first = runtime
            .block_on(check_for_updates_with_base(
                &base,
                installed.clone(),
                TargetPlatform::WindowsX64,
                None,
                CachedReleaseSnapshot::default(),
            ))
            .expect("first check");
        let second = runtime
            .block_on(check_for_updates_with_base(
                &base,
                installed,
                TargetPlatform::WindowsX64,
                None,
                first.snapshot.clone(),
            ))
            .expect("second check");
        let requests = server.join().expect("mock server thread");
        assert_eq!(requests.len(), 2);

        let first_request = requests[0].to_ascii_lowercase();
        assert!(first_request.starts_with("get /releases"));
        assert!(first_request.contains("accept: application/vnd.github+json"));
        assert!(first_request.contains("user-agent: flowdepth/"));
        assert!(!first_request.contains("if-none-match"));

        let second_request = requests[1].to_ascii_lowercase();
        assert!(second_request.contains("if-none-match: \"release-v1\""));

        assert_eq!(
            first.snapshot.releases_etag.as_deref(),
            Some("\"release-v1\"")
        );
        assert_eq!(first.snapshot.releases.len(), 1);
        assert_eq!(second.snapshot.releases.len(), 1);
        assert_eq!(first.outcome, second.outcome);
        assert!(matches!(second.outcome, UpdateOutcome::UpdateAvailable(_)));
    }

    #[test]
    fn mocked_http_fetches_tags_when_no_newer_stable_release_exists() {
        let releases = vec![release(
            "develop-abc1234",
            false,
            true,
            "2026-12-30T00:00:00Z",
            &["flowsurface-x86_64-windows.zip"],
        )];
        let releases_body = serde_json::to_string(&releases).expect("serialize releases");
        let tags_body =
            serde_json::to_string(&vec![tag("v0.9.1"), tag("v0.9.0")]).expect("serialize tags");
        let (base, server) = mock_server(vec![
            http_response("200 OK", &[], &releases_body),
            http_response("200 OK", &[], &tags_body),
        ]);
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let response = runtime
            .block_on(check_for_updates_with_base(
                &base,
                stable_build("0.8.10"),
                TargetPlatform::WindowsX64,
                None,
                CachedReleaseSnapshot::default(),
            ))
            .expect("check");
        let requests = server.join().expect("mock server thread");
        assert_eq!(requests.len(), 2);
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .starts_with("get /releases")
        );
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .starts_with("get /tags?per_page=20")
        );
        assert_eq!(response.snapshot.tags.len(), 2);
        let UpdateOutcome::UpdateAvailable(update) = response.outcome else {
            panic!("expected source tag update");
        };
        assert_eq!(update.availability, ReleaseAvailability::SourceTagOnly);
        assert_eq!(update.available_version, "v0.9.1");
        assert_eq!(update.download_url, None);
    }

    #[test]
    fn mocked_http_surfaces_rate_limit_reset_time() {
        let body = r#"{"message":"API rate limit exceeded"}"#;
        let (base, server) = mock_server(vec![http_response(
            "403 Forbidden",
            &[
                ("X-RateLimit-Remaining", "0"),
                ("X-RateLimit-Reset", "1800000000"),
            ],
            body,
        )]);
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let error = runtime
            .block_on(check_for_updates_with_base(
                &base,
                stable_build("0.8.10"),
                TargetPlatform::WindowsX64,
                None,
                CachedReleaseSnapshot::default(),
            ))
            .expect_err("expected rate limit error");
        server.join().expect("mock server thread");
        let UpdateCheckError::RateLimited {
            retry_after_epoch_secs,
            message,
        } = error
        else {
            panic!("expected rate limited error");
        };
        assert_eq!(retry_after_epoch_secs, Some(1_800_000_000));
        assert!(message.contains("rate limit"));
    }

    fn available_update(tag_name: &str, availability: ReleaseAvailability) -> AvailableUpdate {
        let downloadable = availability == ReleaseAvailability::DownloadableRelease;
        AvailableUpdate {
            installed_version: "v0.8.10".to_string(),
            available_version: tag_name.to_string(),
            tag_name: tag_name.to_string(),
            channel: ReleaseChannel::Stable,
            release_url: format!("https://github.com/Niketion/flowdepth/releases/tag/{tag_name}"),
            download_url: downloadable.then(|| {
                format!(
                    "https://github.com/Niketion/flowdepth/releases/download/{tag_name}/flowdepth.zip"
                )
            }),
            asset_name: downloadable.then(|| "flowdepth.zip".to_string()),
            availability,
            published_at: None,
        }
    }

    fn check_response(outcome: UpdateOutcome) -> CheckResponse {
        CheckResponse {
            outcome,
            snapshot: CachedReleaseSnapshot::default(),
            checked_at: chrono::DateTime::from_timestamp(1_800_000_000, 0)
                .expect("valid timestamp"),
        }
    }

    #[test]
    fn automatic_update_checks_default_and_gate_startup_and_periodic_runs() {
        let now = Instant::now();
        let utc_now = chrono::DateTime::from_timestamp(1_800_000_000, 0).expect("valid timestamp");
        let mut state = UpdateState::with_installed(stable_build("0.8.10"), true, None);
        assert!(state.automatic_checks);
        assert!(state.should_run_startup_check());
        assert!(state.should_run_periodic_check(now, utc_now));

        assert!(state.begin_check(false, now, utc_now));
        assert!(state.in_flight);
        assert_eq!(state.status, UpdateCheckStatus::Checking);
        assert!(!state.begin_check(true, now, utc_now));
        assert!(!state.should_run_startup_check());
        assert!(!state.should_run_periodic_check(now, utc_now));

        state.apply_result(
            Ok(check_response(UpdateOutcome::UpToDate {
                latest_version: "v0.8.10".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: None,
            })),
            now,
        );
        assert!(!state.in_flight);
        assert_eq!(
            state.next_auto_check_at,
            Some(now + PERIODIC_CHECK_INTERVAL)
        );
        assert!(!state.should_run_periodic_check(now, utc_now));
        assert!(state.should_run_periodic_check(now + PERIODIC_CHECK_INTERVAL, utc_now));

        state.set_automatic_checks(false, now + PERIODIC_CHECK_INTERVAL);
        assert!(!state.automatic_checks);
        assert_eq!(state.next_auto_check_at, None);
        assert!(!state.should_run_startup_check());
        assert!(!state.should_run_periodic_check(now + PERIODIC_CHECK_INTERVAL, utc_now));
        assert!(!state.begin_check(false, now + PERIODIC_CHECK_INTERVAL, utc_now));
        assert!(state.begin_check(true, now + PERIODIC_CHECK_INTERVAL, utc_now));
        assert!(state.in_flight);
        state.apply_result(
            Ok(check_response(UpdateOutcome::UpToDate {
                latest_version: "v0.8.10".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: None,
            })),
            now + PERIODIC_CHECK_INTERVAL,
        );
        assert_eq!(state.next_auto_check_at, None);
    }

    #[test]
    fn rate_limit_backoff_defers_periodic_checks_until_reset_while_manual_runs() {
        let now = Instant::now();
        let utc_now = chrono::DateTime::from_timestamp(1_800_000_000, 0).expect("valid timestamp");
        let reset_epoch = 1_800_000_000 + 12 * 60 * 60;
        let reset_at = chrono::DateTime::from_timestamp(reset_epoch, 0).expect("valid timestamp");
        let mut state = UpdateState::with_installed(stable_build("0.8.10"), true, None);
        assert!(state.begin_check(false, now, utc_now));
        state.apply_result(
            Err(UpdateCheckError::RateLimited {
                retry_after_epoch_secs: Some(reset_epoch),
                message: "API rate limit exceeded".to_string(),
            }),
            now,
        );
        assert_eq!(state.rate_limit_reset_at, Some(reset_at));
        assert!(matches!(
            state.status,
            UpdateCheckStatus::Error(UpdateCheckError::RateLimited { .. })
        ));

        let due = now + PERIODIC_CHECK_INTERVAL;
        let before_reset = reset_at - chrono::Duration::seconds(1);
        let after_reset = reset_at + chrono::Duration::seconds(1);
        assert!(!state.should_run_periodic_check(due, before_reset));
        assert!(!state.begin_check(false, due, before_reset));
        assert!(state.begin_check(true, due, before_reset));
        state.apply_result(
            Ok(check_response(UpdateOutcome::UpToDate {
                latest_version: "v0.8.10".to_string(),
                channel: ReleaseChannel::Stable,
                release_url: None,
            })),
            due,
        );
        assert_eq!(state.rate_limit_reset_at, None);

        let mut after_reset_state = UpdateState::with_installed(stable_build("0.8.10"), true, None);
        assert!(after_reset_state.begin_check(false, now, utc_now));
        after_reset_state.apply_result(
            Err(UpdateCheckError::RateLimited {
                retry_after_epoch_secs: Some(reset_epoch),
                message: "API rate limit exceeded".to_string(),
            }),
            now,
        );
        assert!(after_reset_state.should_run_periodic_check(due, after_reset));
        assert!(after_reset_state.begin_check(false, due, after_reset));
    }

    #[test]
    fn dismissal_hides_matching_version_and_allows_newer_notification() {
        let now = Instant::now();
        let mut state = UpdateState::with_installed(stable_build("0.8.10"), true, None);
        state.apply_result(
            Ok(check_response(UpdateOutcome::UpdateAvailable(
                available_update("v0.9.0", ReleaseAvailability::DownloadableRelease),
            ))),
            now,
        );
        assert_eq!(
            state
                .visible_notification()
                .map(|update| update.tag_name.as_str()),
            Some("v0.9.0")
        );
        state.dismiss_notification("v0.9.0".to_string());
        assert!(state.visible_notification().is_none());

        state.apply_result(
            Ok(check_response(UpdateOutcome::UpdateAvailable(
                available_update("v0.9.1", ReleaseAvailability::SourceTagOnly),
            ))),
            now,
        );
        assert_eq!(
            state
                .visible_notification()
                .map(|update| update.tag_name.as_str()),
            Some("v0.9.1")
        );
    }

    #[test]
    fn unreachable_mock_server_returns_offline_error() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let address = listener.local_addr().expect("local addr");
        drop(listener);
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let error = runtime
            .block_on(check_for_updates_with_base(
                &format!("http://{address}"),
                stable_build("0.8.10"),
                TargetPlatform::WindowsX64,
                None,
                CachedReleaseSnapshot::default(),
            ))
            .expect_err("expected offline error");
        assert!(matches!(error, UpdateCheckError::Offline(_)));
    }
}

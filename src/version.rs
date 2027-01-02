pub const GITHUB_REPOSITORY_URL: &str = env!("CARGO_PKG_REPOSITORY");
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const BUILD_GIT_SHA: Option<&str> = option_env!("FLOWSURFACE_GIT_SHA");
pub const BUILD_GIT_BRANCH: Option<&str> = option_env!("FLOWSURFACE_GIT_BRANCH");
pub const BUILD_IS_RELEASE_TAG_RAW: Option<&str> = option_env!("FLOWSURFACE_IS_RELEASE_TAG");
pub const BUILD_IS_OFFICIAL_RELEASE_RAW: Option<&str> =
    option_env!("FLOWSURFACE_IS_OFFICIAL_RELEASE");

pub fn app_build_version_parts() -> (String, Option<String>) {
    let is_official_release = matches!(BUILD_IS_OFFICIAL_RELEASE_RAW, Some("true"));

    let release = format!("v{APP_VERSION}");
    let dev = format!("v{APP_VERSION}-dev");
    // Validated official Release workflow builds include stable releases and
    // release candidates, whether or not HEAD carries a tag. Their canonical
    // display version comes from the Cargo package version, without a local
    // development suffix.
    let is_official_build = is_official_release;

    let Some(sha) = BUILD_GIT_SHA else {
        return if is_official_build {
            (release, None)
        } else {
            (dev, None)
        };
    };

    if is_official_build {
        return (release, None);
    }

    (dev, Some(sha.to_string()))
}

pub fn build_commit_url() -> Option<String> {
    BUILD_GIT_SHA.map(|sha| format!("{GITHUB_REPOSITORY_URL}/commit/{sha}"))
}

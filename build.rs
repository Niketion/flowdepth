#![cfg_attr(test, allow(dead_code))]

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    emit_rerun_directives();

    #[cfg(not(test))]
    embed_windows_icon();

    let Some(git_sha) = git_output(&["rev-parse", "--short=7", "HEAD"]) else {
        return;
    };

    println!("cargo:rustc-env=FLOWSURFACE_GIT_SHA={git_sha}");

    let git_branch =
        git_output(&["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=FLOWSURFACE_GIT_BRANCH={git_branch}");

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let is_release_tag = git_head_has_release_tag(&pkg_version);
    println!(
        "cargo:rustc-env=FLOWSURFACE_IS_RELEASE_TAG={}",
        if is_release_tag { "true" } else { "false" }
    );

    let is_official_release = is_official_release_build();
    println!(
        "cargo:rustc-env=FLOWSURFACE_IS_OFFICIAL_RELEASE={}",
        if is_official_release { "true" } else { "false" }
    );
}

#[cfg(not(test))]
fn embed_windows_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut resource = winresource::WindowsResource::new();
    // Keep the display strings derived from Cargo (for example 1.0.0-rc1),
    // while the numeric VERSIONINFO fields contain only the numeric
    // major.minor.patch version. Product and file identifiers keep the Cargo
    // package identity.
    resource
        .set("FileVersion", &pkg_version)
        .set("ProductVersion", &pkg_version)
        .set_version_info(
            winresource::VersionInfo::FILEVERSION,
            numeric_version(&pkg_version),
        )
        .set_version_info(
            winresource::VersionInfo::PRODUCTVERSION,
            numeric_version(&pkg_version),
        )
        .set_icon("assets/icon.ico")
        .compile()
        .expect("failed to embed the Windows application icon");
}

fn emit_rerun_directives() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    for name in [
        "CARGO_PKG_VERSION",
        "FLOWSURFACE_OFFICIAL_RELEASE",
        "FLOWSURFACE_RELEASE_VERSION",
        "GITHUB_ACTIONS",
        "GITHUB_WORKFLOW",
        "GITHUB_EVENT_NAME",
        "GITHUB_REF",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }

    let mut paths = BTreeSet::new();
    paths.insert(PathBuf::from(".git"));
    for arg in ["--absolute-git-dir", "--git-common-dir"] {
        let Some(dir) = git_output(&["rev-parse", arg]) else {
            continue;
        };
        let dir = if Path::new(&dir).is_absolute() {
            PathBuf::from(dir)
        } else {
            env::current_dir()
                .map(|current| current.join(&dir))
                .unwrap_or_else(|_| PathBuf::from(dir))
        };
        paths.insert(dir.join("HEAD"));
        paths.insert(dir.join("refs"));
        paths.insert(dir.join("packed-refs"));
    }
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

#[cfg(not(test))]
fn numeric_version(pkg_version: &str) -> u64 {
    let core = pkg_version.split(['-', '+']).next().unwrap_or(pkg_version);
    let mut parts = core.split('.').map(|part| part.parse::<u64>().unwrap_or(0));
    let major = parts.next().unwrap_or(0) & 0xFFFF;
    let minor = parts.next().unwrap_or(0) & 0xFFFF;
    let patch = parts.next().unwrap_or(0) & 0xFFFF;
    (major << 48) | (minor << 32) | (patch << 16)
}

fn is_official_release_build() -> bool {
    is_official_release_build_with(|name| env::var(name).ok())
}

fn is_official_release_build_with(get_env: impl Fn(&str) -> Option<String>) -> bool {
    if !env_var_is_truthy(&get_env, "FLOWSURFACE_OFFICIAL_RELEASE") {
        return false;
    }

    if !env_var_is_truthy(&get_env, "GITHUB_ACTIONS") {
        return false;
    }

    let workflow = get_env("GITHUB_WORKFLOW").unwrap_or_default();
    let event = get_env("GITHUB_EVENT_NAME").unwrap_or_default();
    let git_ref = get_env("GITHUB_REF").unwrap_or_default();
    if workflow != "Release" || event != "workflow_dispatch" || git_ref != "refs/heads/main" {
        return false;
    }

    let expected_version = get_env("FLOWSURFACE_RELEASE_VERSION").unwrap_or_default();
    let cargo_version = get_env("CARGO_PKG_VERSION").unwrap_or_default();
    !expected_version.is_empty() && expected_version == cargo_version
}

fn env_var_is_truthy(get_env: &impl Fn(&str) -> Option<String>, name: &str) -> bool {
    let Some(value) = get_env(name) else {
        return false;
    };

    value == "1"
        || value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("yes")
        || value.eq_ignore_ascii_case("on")
}

fn git_output(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8(output.stdout).ok()?;
    let value = stdout.trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

fn git_head_has_release_tag(pkg_version: &str) -> bool {
    let Some(tags) = git_output(&["tag", "--points-at", "HEAD"]) else {
        return false;
    };

    let prefixed = format!("v{pkg_version}");
    tags.lines().any(|tag| {
        let value = tag.trim();
        value == pkg_version || value == prefixed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn base_env() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            ("FLOWSURFACE_OFFICIAL_RELEASE", "1"),
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_WORKFLOW", "Release"),
            ("GITHUB_EVENT_NAME", "workflow_dispatch"),
            ("GITHUB_REF", "refs/heads/main"),
            ("FLOWSURFACE_RELEASE_VERSION", "1.0.0-rc1"),
            ("CARGO_PKG_VERSION", "1.0.0-rc1"),
        ])
    }

    fn accepted(env: &HashMap<&'static str, &'static str>) -> bool {
        is_official_release_build_with(|name| env.get(name).map(|value| value.to_string()))
    }

    #[test]
    fn accepts_release_metadata_without_a_tag() {
        let env = base_env();
        assert!(accepted(&env));

        let mut truthy = base_env();
        truthy.insert("FLOWSURFACE_OFFICIAL_RELEASE", "true");
        truthy.insert("GITHUB_ACTIONS", "1");
        assert!(accepted(&truthy));
    }

    #[test]
    fn rejects_missing_or_mismatched_release_metadata() {
        for key in [
            "FLOWSURFACE_OFFICIAL_RELEASE",
            "GITHUB_ACTIONS",
            "GITHUB_WORKFLOW",
            "GITHUB_EVENT_NAME",
            "GITHUB_REF",
            "FLOWSURFACE_RELEASE_VERSION",
            "CARGO_PKG_VERSION",
        ] {
            let mut env = base_env();
            env.remove(key);
            assert!(!accepted(&env), "missing {key} must be rejected");
        }

        let mut disabled = base_env();
        disabled.insert("FLOWSURFACE_OFFICIAL_RELEASE", "0");
        assert!(!accepted(&disabled));

        let mut not_actions = base_env();
        not_actions.insert("GITHUB_ACTIONS", "false");
        assert!(!accepted(&not_actions));

        let mut wrong_workflow = base_env();
        wrong_workflow.insert("GITHUB_WORKFLOW", "Develop CI");
        assert!(!accepted(&wrong_workflow));

        let mut wrong_event = base_env();
        wrong_event.insert("GITHUB_EVENT_NAME", "push");
        assert!(!accepted(&wrong_event));

        for wrong_ref in [
            "refs/heads/develop",
            "refs/tags/v1.0.0-rc1",
            "refs/pull/1/merge",
        ] {
            let mut env = base_env();
            env.insert("GITHUB_REF", wrong_ref);
            assert!(!accepted(&env), "{wrong_ref} must be rejected");
        }

        let mut wrong_expected = base_env();
        wrong_expected.insert("FLOWSURFACE_RELEASE_VERSION", "1.0.0");
        assert!(!accepted(&wrong_expected));

        let mut empty_expected = base_env();
        empty_expected.insert("FLOWSURFACE_RELEASE_VERSION", "");
        assert!(!accepted(&empty_expected));

        let mut prefixed_expected = base_env();
        prefixed_expected.insert("FLOWSURFACE_RELEASE_VERSION", "v1.0.0-rc1");
        assert!(!accepted(&prefixed_expected));
    }
}

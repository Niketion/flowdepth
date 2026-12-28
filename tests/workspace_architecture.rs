//! Lightweight architecture checks for the Flowdepth workspace boundaries.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

const EXPECTED_WORKSPACE_PACKAGES: [&str; 6] = [
    "flowsurface",
    "flowsurface-cache",
    "flowsurface-data",
    "flowsurface-exchange",
    "flowsurface-gex",
    "flowsurface-indicator-engine",
];

const GUI_RENDERING_DEPENDENCIES: [&str; 8] = [
    "iced",
    "iced_core",
    "iced_wgpu",
    "iced_runtime",
    "iced_widget",
    "wgpu",
    "winit",
    "rfd",
];

const FORBIDDEN_FACADE_ITEMS: [&str; 8] = [
    "mod", "fn", "struct", "enum", "trait", "impl", "static", "const",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_repo_file(relative_path: &str) -> String {
    let path = repo_root().join(relative_path);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
}

fn dependency_names(package: &Value) -> Vec<&str> {
    package["dependencies"]
        .as_array()
        .expect("package has a dependencies array")
        .iter()
        .map(|dependency| {
            dependency["name"]
                .as_str()
                .expect("dependency has a package name")
        })
        .collect()
}

fn normal_dependency_names(package: &Value) -> Vec<&str> {
    package["dependencies"]
        .as_array()
        .expect("package has a dependencies array")
        .iter()
        .filter(|dependency| dependency["kind"].is_null())
        .map(|dependency| {
            dependency["name"]
                .as_str()
                .expect("dependency has a package name")
        })
        .collect()
}

fn strip_comments_and_attributes(source: &str) -> String {
    let characters: Vec<char> = source.chars().collect();
    let mut stripped = String::with_capacity(source.len());
    let mut index = 0;
    while index < characters.len() {
        if characters[index] == '/' && characters.get(index + 1) == Some(&'/') {
            while index < characters.len() && characters[index] != '\n' {
                index += 1;
            }
        } else if characters[index] == '#' && characters.get(index + 1) == Some(&'[') {
            index += 2;
            let mut depth = 1usize;
            while index < characters.len() && depth > 0 {
                match characters[index] {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    '"' => {
                        index += 1;
                        while index < characters.len() {
                            if characters[index] == '\\' {
                                index += 2;
                            } else if characters[index] == '"' {
                                break;
                            } else {
                                index += 1;
                            }
                        }
                    }
                    _ => {}
                }
                index += 1;
            }
        } else {
            stripped.push(characters[index]);
            index += 1;
        }
    }
    stripped
}

fn identifier_tokens(source: &str) -> Vec<&str> {
    source
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .filter(|token| !token.is_empty())
        .collect()
}

fn assert_facade_only_reexports(relative_path: &str) {
    let source = read_repo_file(relative_path);
    let stripped = strip_comments_and_attributes(&source);
    let code = stripped
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    for token in identifier_tokens(&code) {
        assert!(
            !FORBIDDEN_FACADE_ITEMS.contains(&token),
            "{relative_path} must only re-export items, but contains `{token}`"
        );
    }
}

fn assert_no_public_module_declarations(relative_path: &str) {
    let source = read_repo_file(relative_path);
    let stripped = strip_comments_and_attributes(&source);
    let tokens = identifier_tokens(&stripped);
    let has_public_module = tokens
        .windows(2)
        .any(|window| window[0] == "pub" && window[1] == "mod");
    assert!(
        !has_public_module,
        "{relative_path} must keep internal modules private"
    );
}

fn assert_no_unhidden_public_statics(relative_path: &str) {
    let source = read_repo_file(relative_path);
    let lines: Vec<&str> = source.lines().collect();
    for (line_index, line) in lines.iter().enumerate() {
        let Some(after_visibility) = line.trim_start().strip_prefix("pub static ") else {
            continue;
        };
        let name: String = after_visibility
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        if name != "CACHE_EPOCH_TEST_LOCK" {
            panic!(
                "{relative_path}:{} exposes public static `{name}`; keep singletons private",
                line_index + 1
            );
        }
        let mut attributes = Vec::new();
        let mut attribute_index = line_index;
        while attribute_index > 0 {
            let previous = lines[attribute_index - 1].trim();
            if previous.starts_with("#[") {
                attributes.push(previous);
                attribute_index -= 1;
            } else {
                break;
            }
        }
        assert!(
            attributes.contains(&"#[doc(hidden)]"),
            "{relative_path}:{}: CACHE_EPOCH_TEST_LOCK must stay #[doc(hidden)]",
            line_index + 1
        );
        assert!(
            attributes.contains(&"#[cfg(any(test, feature = \"test-support\"))]"),
            "{relative_path}:{}: CACHE_EPOCH_TEST_LOCK must stay gated behind test-support",
            line_index + 1
        );
    }
}

#[test]
fn workspace_dependency_boundaries_and_acyclicity() {
    let manifest_path = repo_root().join("Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            manifest_path
                .to_str()
                .expect("workspace manifest path is valid UTF-8"),
        ])
        .output()
        .expect("failed to run `cargo metadata`");
    assert!(
        output.status.success(),
        "`cargo metadata` failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value =
        serde_json::from_slice(&output.stdout).expect("`cargo metadata` output is valid JSON");
    let packages = metadata["packages"]
        .as_array()
        .expect("metadata contains a packages array");

    let mut package_names: Vec<&str> = packages
        .iter()
        .map(|package| package["name"].as_str().expect("package has a name"))
        .collect();
    package_names.sort_unstable();
    let mut expected_names = EXPECTED_WORKSPACE_PACKAGES.to_vec();
    expected_names.sort_unstable();
    assert_eq!(
        package_names, expected_names,
        "workspace package names must match the expected members"
    );

    let package_by_name: BTreeMap<&str, &Value> = packages
        .iter()
        .map(|package| {
            (
                package["name"].as_str().expect("package has a name"),
                package,
            )
        })
        .collect();
    let workspace_names: BTreeSet<&str> = package_names.iter().copied().collect();

    for package_name in ["flowsurface-cache", "flowsurface-gex"] {
        let package = package_by_name
            .get(package_name)
            .unwrap_or_else(|| panic!("missing workspace package `{package_name}`"));
        let dependencies = dependency_names(package);
        assert!(
            !dependencies.contains(&"flowsurface"),
            "{package_name} must not depend on flowsurface"
        );
        for forbidden in GUI_RENDERING_DEPENDENCIES {
            assert!(
                !dependencies.contains(&forbidden),
                "{package_name} must not depend on GUI/rendering crate `{forbidden}`"
            );
        }
    }

    let cache_package = package_by_name["flowsurface-cache"];
    let cache_dependencies = dependency_names(cache_package);
    assert!(
        !cache_dependencies.contains(&"flowsurface-gex"),
        "flowsurface-cache must not depend on flowsurface-gex"
    );
    let cache_normal_dependencies = normal_dependency_names(cache_package);
    for required in ["flowsurface-data", "flowsurface-exchange"] {
        assert!(
            cache_normal_dependencies.contains(&required),
            "flowsurface-cache must directly depend on `{required}`"
        );
    }

    let gex_normal_dependencies = normal_dependency_names(package_by_name["flowsurface-gex"]);
    for required in [
        "flowsurface-cache",
        "flowsurface-data",
        "flowsurface-exchange",
    ] {
        assert!(
            gex_normal_dependencies.contains(&required),
            "flowsurface-gex must directly depend on `{required}`"
        );
    }

    let cache_features = cache_package["features"]
        .as_object()
        .expect("flowsurface-cache has a features object");
    let default_features = cache_features
        .get("default")
        .and_then(Value::as_array)
        .map(|features| {
            features
                .iter()
                .map(|feature| feature.as_str().expect("feature names are strings"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(
        !default_features.contains(&"test-support"),
        "flowsurface-cache default features must not include test-support"
    );

    let mut internal_dependencies: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for &package_name in &workspace_names {
        let dependencies = normal_dependency_names(package_by_name[package_name])
            .into_iter()
            .filter(|dependency| workspace_names.contains(*dependency))
            .collect::<BTreeSet<_>>();
        internal_dependencies.insert(package_name, dependencies);
    }

    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut pending_dependencies: HashMap<&str, usize> = HashMap::new();
    for (&package_name, dependencies) in &internal_dependencies {
        pending_dependencies.insert(package_name, dependencies.len());
        for &dependency in dependencies {
            dependents.entry(dependency).or_default().push(package_name);
        }
    }
    let mut ready: VecDeque<&str> = pending_dependencies
        .iter()
        .filter_map(|(&package_name, &count)| (count == 0).then_some(package_name))
        .collect();
    let mut visited = 0usize;
    while let Some(package_name) = ready.pop_front() {
        visited += 1;
        if let Some(dependent_names) = dependents.get(package_name) {
            for &dependent in dependent_names {
                let count = pending_dependencies
                    .get_mut(dependent)
                    .expect("dependent is a workspace package");
                *count -= 1;
                if *count == 0 {
                    ready.push_back(dependent);
                }
            }
        }
    }
    let remaining: Vec<&str> = pending_dependencies
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(package_name, _)| *package_name)
        .collect();
    assert_eq!(
        visited,
        EXPECTED_WORKSPACE_PACKAGES.len(),
        "workspace internal dependency graph contains a cycle involving {remaining:?}"
    );
}

#[test]
fn compatibility_facades_contain_no_duplicated_implementation() {
    for facade in ["src/connector/persistent_cache.rs", "src/connector/gex.rs"] {
        assert_facade_only_reexports(facade);
    }
    for legacy_directory in ["src/connector/persistent_cache", "src/connector/gex"] {
        let path = repo_root().join(legacy_directory);
        assert!(
            !path.exists(),
            "legacy facade directory {} must not exist",
            path.display()
        );
    }
}

#[test]
fn extracted_crates_keep_internal_modules_and_singletons_private() {
    for crate_root in ["cache/src/lib.rs", "gex/src/lib.rs"] {
        assert_no_public_module_declarations(crate_root);
        assert_no_unhidden_public_statics(crate_root);
    }
}

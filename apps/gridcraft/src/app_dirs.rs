//! The one place a GridCraft data root is resolved, so the nightly profile and the platform
//! default can never disagree.
//!
//! Everything the desktop writes about the user lives under [`config_dir`]: `ui.json`,
//! `prefs.json` and `logs/` (see `logging`). The control channel's token folder is resolved by
//! `gridcraft_mcp` from the same root at start-up. Nothing else in the app persists user state.
//! A nightly takes its root from the Launcher's validated profile and nothing else, so stable has
//! no environment override of its own: the platform's published folder is the whole story.

use std::ffi::OsString;
use std::path::PathBuf;

fn default_config_dir(platform: &str, env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    match platform {
        "macos" => env("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/Gradespace Sheets")),
        "windows" => env("APPDATA").map(|a| PathBuf::from(a).join("Gradespace Sheets")),
        _ => env("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("gridcraft")),
    }
}

/// The folder the settings and the log files live in.
pub fn config_dir_for(platform: &str, env: &impl Fn(&str) -> Option<OsString>, nightly_root: Option<&std::path::Path>) -> Option<PathBuf> {
    match nightly_root {
        // The profile was already validated (absolute, fenced, writable) before this runs.
        Some(root) => Some(root.to_path_buf()),
        None => default_config_dir(platform, env),
    }
}

pub fn config_dir() -> Option<PathBuf> {
    config_dir_for(std::env::consts::OS, &|key| std::env::var_os(key), crate::launch_profile::current().root())
}

/// The folder the program this one is based on keeps its settings in on macOS and Windows (on
/// Linux both use `gridcraft`, so there is nothing to copy).
fn upstream_config_dir(platform: &str, env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    match platform {
        "macos" => env("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/GridCraft")), // brand-ok: upstream's folder
        "windows" => env("APPDATA").map(|a| PathBuf::from(a).join("GridCraft")),                        // brand-ok: upstream's folder
        _ => None,
    }
}

/// The earlier folder to copy settings from, and the new one, when the new one does not exist yet
/// and the earlier one does. Never for a nightly, whose profile is its own.
fn adoption_for(
    platform: &str,
    env: &impl Fn(&str) -> Option<OsString>,
    nightly_root: Option<&std::path::Path>,
    is_dir: impl Fn(&std::path::Path) -> bool,
) -> Option<(PathBuf, PathBuf)> {
    if nightly_root.is_some() {
        return None;
    }
    let (old, new) = (upstream_config_dir(platform, env)?, default_config_dir(platform, env)?);
    (old != new && is_dir(&old) && !new.exists()).then_some((old, new))
}

/// Gradespace Sheets keeps its settings in a folder of its own. On the first start, the settings
/// of the program it is based on are copied there, so nothing is lost; that folder is left as it
/// is. `None` when there was nothing to copy.
pub fn adopt_upstream_settings() -> Option<std::io::Result<()>> {
    let (old, new) = adoption_for(std::env::consts::OS, &|key| std::env::var_os(key), crate::launch_profile::current().root(), |p| p.is_dir())?;
    let copied = copy_folder(&old, &new);
    if copied.is_err() {
        // A half-made copy would count as done and block the next try: take it away. It is the
        // folder this run made, since adoption only happens when ours does not exist yet.
        let _ = std::fs::remove_dir_all(&new);
    }
    Some(copied)
}

/// Copy `from` into a new folder `to`: folders and plain files only (links and the like are
/// skipped), and not the logs, which belong to the other program's runs.
fn copy_folder(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            if entry.file_name() != "logs" {
                copy_folder(&entry.path(), &target)?;
            }
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Where the log files live: `logs` in the settings folder, next to `ui.json`.
pub fn log_dir() -> Option<PathBuf> {
    Some(config_dir()?.join("logs"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: BTreeMap<String, OsString> = pairs.iter().map(|(k, v)| ((*k).to_string(), OsString::from(v))).collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn each_platform_keeps_its_published_folder() {
        // The base is joined with the host's own separator, so these hold on any machine the gate
        // runs on: what each platform publishes is the folder name, not how the host spells a slash.
        let appdata = PathBuf::from(r"C:\Users\u\AppData\Roaming");
        assert_eq!(config_dir_for("windows", &env(&[("APPDATA", &appdata.to_string_lossy())]), None), Some(appdata.join("Gradespace Sheets")));
        let home = PathBuf::from("/home/u");
        assert_eq!(
            config_dir_for("macos", &env(&[("HOME", &home.to_string_lossy())]), None),
            Some(home.join("Library/Application Support/Gradespace Sheets"))
        );
        assert_eq!(config_dir_for("linux", &env(&[("HOME", &home.to_string_lossy())]), None), Some(home.join(".config").join("gridcraft")));
        assert_eq!(
            config_dir_for("linux", &env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", &home.to_string_lossy())]), None),
            Some(PathBuf::from("/xdg").join("gridcraft"))
        );
        assert_eq!(config_dir_for("linux", &env(&[("XDG_CONFIG_HOME", "")]), None), None);
    }

    #[test]
    fn an_empty_xdg_config_home_falls_back_to_the_home_folder() {
        let home = PathBuf::from("/home/u");
        let home_str = home.to_string_lossy().into_owned();
        assert_eq!(
            config_dir_for("linux", &env(&[("XDG_CONFIG_HOME", ""), ("HOME", &home_str)]), None),
            Some(home.join(".config").join("gridcraft"))
        );
        assert_eq!(
            config_dir_for("linux", &env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", &home_str)]), None),
            Some(PathBuf::from("/xdg").join("gridcraft"))
        );
    }

    #[test]
    fn the_nightly_profile_is_the_whole_answer() {
        let profile = std::path::Path::new("/var/lib/gridcraft-nightly/profile");
        assert_eq!(config_dir_for("linux", &env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/u")]), Some(profile)), Some(profile.to_path_buf()));
        assert_eq!(config_dir_for("linux", &env(&[("HOME", "/home/u")]), Some(profile)).unwrap().join("logs"), profile.join("logs"));
    }

    #[test]
    fn the_earlier_settings_are_copied_once_and_never_into_a_nightly() {
        let dir = std::env::temp_dir().join(format!("gs-sheets-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join("Library/Application Support/GridCraft"); // brand-ok: upstream's folder
        std::fs::create_dir_all(old.join("logs")).unwrap();
        std::fs::write(old.join("ui.json"), b"{}").unwrap();
        std::fs::write(old.join("logs/run.log"), b"old").unwrap();
        let home = dir.to_string_lossy().into_owned();
        let pairs = [("HOME", home.as_str())];
        let env = env(&pairs);
        let (from, to) = adoption_for("macos", &env, None, |p| p.is_dir()).expect("something to copy");
        assert_eq!(to, dir.join("Library/Application Support/Gradespace Sheets"));
        assert!(adoption_for("macos", &env, Some(&dir), |p| p.is_dir()).is_none(), "a nightly keeps its own profile");
        copy_folder(&from, &to).unwrap();
        assert!(to.join("ui.json").is_file() && !to.join("logs").exists());
        assert!(old.join("ui.json").is_file(), "the earlier folder is left as it was");
        assert!(adoption_for("macos", &env, None, |p| p.is_dir()).is_none(), "only the first start copies");
        assert!(adoption_for("linux", &env, None, |p| p.is_dir()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

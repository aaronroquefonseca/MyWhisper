//! Temporary update check: once per GUI launch, ask `gh` for the
//! newest private-release tag and remember it when newer than this
//! build. Surfaced on the Home banner. Silent on any failure (no
//! gh, offline, bad tag). No auto-install: updates stay an explicit
//! `update.sh` run.

use std::sync::{Mutex, OnceLock};

/// None = no check completed yet (or all failed); Some(None) =
/// checked and current; Some(Some(tag)) = newer release found.
static STATE: OnceLock<Mutex<Option<Option<String>>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Option<String>>> {
    STATE.get_or_init(|| Mutex::new(None))
}

fn parse_ver(version: &str) -> Option<(u64, u64, u64)> {
    let parse_component = |component: &str| {
        if component.bytes().all(|byte| byte.is_ascii_digit())
            && (component == "0" || !component.starts_with('0'))
        {
            component.parse::<u64>().ok()
        } else {
            None
        }
    };
    let mut components = version.split('.');
    let version = (
        parse_component(components.next()?)?,
        parse_component(components.next()?)?,
        parse_component(components.next()?)?,
    );
    components.next().is_none().then_some(version)
}

/// Fire-and-forget check (GUI startup only, never the service).
pub fn check_for_updates() {
    std::thread::spawn(|| {
        let out = std::process::Command::new("gh")
            .args([
                "api",
                "repos/aaronroquefonseca/MyWhisper/releases/latest",
                "--jq",
                r#"select(.draft == false and .prerelease == false) | .tag_name as $tag | select(any(.assets[]; .name == "mywhisper-\($tag)-x86_64-unknown-linux-gnu.tar.gz")) | $tag"#,
            ])
            .output();
        let Ok(out) = out else { return };
        if !out.status.success() {
            return;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let tag = stdout.trim();
        let (Some(latest), Some(current)) = (
            tag.strip_prefix('v').and_then(parse_ver),
            parse_ver(env!("CARGO_PKG_VERSION")),
        ) else {
            return;
        };
        if latest > current {
            *slot().lock().unwrap() = Some(Some(tag.to_owned()));
            eprintln!("[update] newer release available: {tag}");
        } else {
            *slot().lock().unwrap() = Some(None);
        }
    });
}

/// Newer release tag (e.g. "v0.9.1"), if the startup check found one.
pub fn available_update() -> Option<String> {
    slot().lock().unwrap().clone().flatten()
}

/// Where to get it: the release page works for every way of installing.
pub const DOWNLOAD_URL: &str = "https://github.com/aaronroquefonseca/MyWhisper/releases/latest";

/// Tri-state for settings UI.
pub enum UpdateState {
    Unknown,
    Current,
    Newer(String),
}

pub fn update_state() -> UpdateState {
    match slot().lock().unwrap().clone() {
        None => UpdateState::Unknown,
        Some(None) => UpdateState::Current,
        Some(Some(v)) => UpdateState::Newer(v),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_ver;

    #[test]
    fn stable_versions_require_three_canonical_components() {
        assert_eq!(parse_ver("0.9.4"), Some((0, 9, 4)));
        assert!(parse_ver("1.10.0") > parse_ver("1.9.0"));
        for version in ["0.9", "0.9.4.0", "0.9.4-rc.1", "0.09.4", "0.9.+4"] {
            assert_eq!(parse_ver(version), None, "{version}");
        }
    }
}

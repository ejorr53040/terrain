//! Hand tracking for terrain: where hands come from (`HandSource`) and what
//! they are doing (`HandState`). No Bevy dependency.

pub mod capture;
mod frame;
mod hand_tracker;
mod image;
mod landmarks;
mod live;
mod model;
mod palm;
mod region;
mod smoothing;
mod source;
mod state;
#[cfg(feature = "synthetic")]
pub mod synthetic;

pub use frame::{Hand, HandFrame, Handedness, landmark};
pub use hand_tracker::{HandTracker, TrackedHand};
pub use image::RgbaImage;
pub use landmarks::{LANDMARK_MODEL, LandmarkModel};
pub use live::{LiveHands, LiveTracker, TrackedFrame};
pub use palm::{PALM_MODEL, PalmDetector};
pub use region::HandRegion;
pub use source::{HandSource, ReplaySource};
pub use state::{
    CalibrationError, CameraModel, FORGET_AFTER_MS, HandState, HandStateEstimator, TrackedHands,
};

use std::{ffi::OsString, path::PathBuf};

/// Where terrain keeps what the user saves: `%APPDATA%\terrain` on Windows,
/// `~/Library/Application Support/terrain` on macOS, and elsewhere
/// `$XDG_CONFIG_HOME/terrain`, or `~/.config/terrain`. An empty or relative
/// `XDG_CONFIG_HOME` is ignored, as the spec says.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_on(std::env::consts::OS, |key| std::env::var_os(key))
}

/// `config_dir` on `os`, reading the environment through `var`.
fn config_dir_on(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let home = || var("HOME").map(PathBuf::from);
    let config = match os {
        "windows" => PathBuf::from(var("APPDATA")?),
        "macos" => home()?.join("Library").join("Application Support"),
        _ => var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            // Absolute on Unix; has_root reads the same on every host, for the tests.
            .filter(|p| p.has_root())
            .or_else(|| Some(home()?.join(".config")))?,
    };
    Some(config.join("terrain"))
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, path::Path};

    use super::config_dir_on;

    /// An environment holding only `vars`.
    fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |key| vars.iter().find(|(k, _)| *k == key).map(|(_, v)| v.into())
    }

    #[test]
    fn linux_uses_xdg_config_home_else_dot_config() {
        let home = [("HOME", "/home/a")];
        let xdg = [("HOME", "/home/a"), ("XDG_CONFIG_HOME", "/cfg")];
        let relative = [("HOME", "/home/a"), ("XDG_CONFIG_HOME", "cfg")];
        let empty = [("HOME", "/home/a"), ("XDG_CONFIG_HOME", "")];
        let at = |vars| config_dir_on("linux", env(vars));
        assert_eq!(at(&xdg).as_deref(), Some(Path::new("/cfg/terrain")));
        assert_eq!(
            at(&home).as_deref(),
            Some(Path::new("/home/a/.config/terrain"))
        );
        assert_eq!(
            at(&relative).as_deref(),
            Some(Path::new("/home/a/.config/terrain"))
        );
        assert_eq!(
            at(&empty).as_deref(),
            Some(Path::new("/home/a/.config/terrain"))
        );
        assert_eq!(at(&[]), None);
    }

    #[test]
    fn windows_uses_appdata() {
        let vars = [
            ("APPDATA", r"C:\Users\a\AppData\Roaming"),
            ("HOME", "/home/a"),
        ];
        assert_eq!(
            config_dir_on("windows", env(&vars)),
            Some(Path::new(r"C:\Users\a\AppData\Roaming").join("terrain"))
        );
        assert_eq!(config_dir_on("windows", env(&[("HOME", "/home/a")])), None);
    }

    #[test]
    fn macos_uses_application_support() {
        let vars = [("HOME", "/Users/a"), ("XDG_CONFIG_HOME", "/cfg")];
        assert_eq!(
            config_dir_on("macos", env(&vars)).as_deref(),
            Some(Path::new("/Users/a/Library/Application Support/terrain"))
        );
    }
}

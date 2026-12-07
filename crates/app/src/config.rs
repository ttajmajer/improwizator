//! Global MIDI learn config file: path resolution, tolerant load, atomic save.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use impro_plugin::learn::LearnConfig;

const DIR: &str = "improwizator";
const FILE: &str = "midi-learn.conf";

pub fn config_path(get_env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let non_empty = |key: &str| get_env(key).filter(|v| !v.is_empty());
    let base = match non_empty("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => PathBuf::from(non_empty("HOME")?).join(".config"),
    };
    Some(base.join(DIR).join(FILE))
}

/// A missing file is not an error and yields the default config.
pub fn load(path: &Path) -> Result<LearnConfig, String> {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(|t| LearnConfig::from_text(&t))
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LearnConfig::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn save(path: &Path, cfg: &LearnConfig) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir).map_err(err)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".tmp{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(cfg.to_text().as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(err(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use impro_plugin::learn::{Action, Mapping, Source, SourceKind, Target};

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("impro-config-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn sample() -> LearnConfig {
        let mut cfg = LearnConfig {
            omni: true,
            input: Some("Port A".into()),
            ..Default::default()
        };
        cfg.map.insert(Mapping {
            source: Source {
                kind: SourceKind::Cc,
                number: 7,
                channel: 2,
            },
            target: Target::Action(Action::Panic),
        });
        cfg
    }

    #[test]
    fn path_from_xdg() {
        let p = config_path(env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]));
        assert_eq!(p, Some(PathBuf::from("/x/improwizator/midi-learn.conf")));
    }

    #[test]
    fn path_ignores_empty_or_relative_xdg() {
        for xdg in ["", "rel/dir"] {
            let p = config_path(env(&[("XDG_CONFIG_HOME", xdg), ("HOME", "/h")]));
            assert_eq!(
                p,
                Some(PathBuf::from("/h/.config/improwizator/midi-learn.conf"))
            );
        }
    }

    #[test]
    fn path_home_only_and_nothing() {
        let p = config_path(env(&[("HOME", "/h")]));
        assert_eq!(
            p,
            Some(PathBuf::from("/h/.config/improwizator/midi-learn.conf"))
        );
        assert_eq!(config_path(env(&[])), None);
        assert_eq!(config_path(env(&[("HOME", "")])), None);
    }

    #[test]
    fn missing_file_is_default() {
        let d = tmp_dir("missing");
        assert_eq!(load(&d.join("none.conf")), Ok(LearnConfig::default()));
    }

    #[test]
    fn save_creates_dir_roundtrips_and_leaves_no_tmp() {
        let d = tmp_dir("rt");
        let path = d.join("a/b").join(FILE);
        let cfg = sample();
        save(&path, &cfg).unwrap();
        save(&path, &cfg).unwrap();
        assert_eq!(load(&path), Ok(cfg));
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE)]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn garbage_loads_what_it_can() {
        let d = tmp_dir("garbage");
        fs::create_dir_all(&d).unwrap();
        let path = d.join(FILE);
        fs::write(&path, "junk\n\u{1}=\nomni=1\nmap=bad\ninput=X\n").unwrap();
        let cfg = load(&path).unwrap();
        assert!(cfg.omni);
        assert_eq!(cfg.input.as_deref(), Some("X"));
        fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(load(&path).is_err());
        let _ = fs::remove_dir_all(&d);
    }
}

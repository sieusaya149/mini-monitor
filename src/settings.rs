//! What the user chose, kept in `%APPDATA%\mini-monitor\settings.txt`.
use crate::sample::Sort;
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    /// Top left corner of the window. `None` until it was moved.
    pub position: Option<(i32, i32)>,
    pub sort: Sort,
    pub group_by_name: bool,
    pub always_on_top: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { position: None, sort: Sort::Cpu, group_by_name: true, always_on_top: true }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("mini-monitor").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let text = path().and_then(|p| fs::read_to_string(p).ok());
        Self::parse(&text.unwrap_or_default())
    }

    /// Failing to save is not worth interrupting the user for.
    pub fn save(&self) {
        if let Some(path) = path() {
            let _ = path.parent().map(fs::create_dir_all);
            let _ = fs::write(path, self.to_text());
        }
    }

    /// Unknown keys and broken values fall back to the defaults.
    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        let (mut x, mut y) = (None, None);
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let value = value.trim();
            match key.trim() {
                "x" => x = value.parse().ok(),
                "y" => y = value.parse().ok(),
                "sort" => {
                    s.sort = match value {
                        "memory" => Sort::Memory,
                        "io" => Sort::Io,
                        _ => Sort::Cpu,
                    }
                }
                "group_by_name" => s.group_by_name = value != "false",
                "always_on_top" => s.always_on_top = value != "false",
                _ => {}
            }
        }
        s.position = x.zip(y);
        s
    }

    fn to_text(self) -> String {
        let sort = match self.sort {
            Sort::Cpu => "cpu",
            Sort::Memory => "memory",
            Sort::Io => "io",
        };
        let mut text = format!(
            "sort={sort}\ngroup_by_name={}\nalways_on_top={}\n",
            self.group_by_name, self.always_on_top
        );
        if let Some((x, y)) = self.position {
            text += &format!("x={x}\ny={y}\n");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn come_back_as_saved() {
        let s = Settings {
            position: Some((-1200, 40)),
            sort: Sort::Io,
            group_by_name: false,
            always_on_top: false,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse(&Settings::default().to_text()), Settings::default());
    }

    #[test]
    fn broken_file_means_defaults() {
        assert_eq!(Settings::parse("x=12\ny=oops\nsort=?\nnonsense"), Settings::default());
    }
}

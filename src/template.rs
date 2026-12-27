//! File name templates such as `<yyyy>-<MM>/<title>--<HH>h`.
//! `/` in the template creates sub-directories; `/` inside a substituted value
//! (for example in a window title) never does.

use std::path::PathBuf;

use chrono::{DateTime, Datelike, Local, Timelike};

/// Longest single path component in bytes; leaves room for suffix and extension.
const MAX_COMPONENT: usize = 200;

pub const HELP: &str = "<yyyy> <yy> <MM> <dd> <HH> <mm> <ss> <ms> <unix> — дата и время
<title> <app> — заголовок окна и приложение
<mode> <w> <h> — режим захвата и размер
<#> или <####> — счётчик (число # задаёт ширину)
/ — поддиректория";

pub struct Vars {
    pub time: DateTime<Local>,
    pub title: String,
    pub app: String,
    pub mode: &'static str,
    pub width: u32,
    pub height: u32,
    pub counter: u64,
}

impl Vars {
    fn value(&self, token: &str) -> Option<String> {
        let t = &self.time;
        Some(match token {
            "yyyy" => format!("{:04}", t.year()),
            "yy" => format!("{:02}", t.year() % 100),
            "MM" => format!("{:02}", t.month()),
            "dd" => format!("{:02}", t.day()),
            "HH" => format!("{:02}", t.hour()),
            "mm" => format!("{:02}", t.minute()),
            "ss" => format!("{:02}", t.second()),
            "ms" => format!("{:03}", t.timestamp_subsec_millis() % 1000),
            "unix" => t.timestamp().to_string(),
            "title" => or_desktop(&self.title),
            "app" => or_desktop(&self.app),
            "mode" => self.mode.to_string(),
            "w" => self.width.to_string(),
            "h" => self.height.to_string(),
            _ if !token.is_empty() && token.bytes().all(|b| b == b'#') => {
                format!("{:0width$}", self.counter, width = token.len())
            }
            _ => return None,
        })
    }

    fn expand(&self, part: &str) -> String {
        let mut out = String::new();
        let mut rest = part;
        while let Some(start) = rest.find('<') {
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            match rest.find('>').and_then(|end| Some((end, self.value(&rest[1..end])?))) {
                Some((end, value)) => {
                    out.push_str(&value);
                    rest = &rest[end + 1..];
                }
                // Unknown tokens stay visible so that typos are noticed.
                None => {
                    out.push('<');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// Relative path without extension. Never escapes the save directory.
    pub fn render(&self, template: &str) -> PathBuf {
        let mut parts: Vec<String> = template
            .split('/')
            .map(|p| truncate(clean(&self.expand(p))))
            .filter(|p| !p.is_empty() && p != "." && p != "..")
            .collect();
        if template.ends_with('/') || parts.is_empty() {
            parts.push("screenshot".into());
        }
        parts.iter().collect()
    }
}

/// No window had focus: avoid names that start with a bare separator.
fn or_desktop(value: &str) -> String {
    let value = clean(value);
    if value.is_empty() { "desktop".into() } else { value }
}

fn clean(value: &str) -> String {
    let replaced: String = value
        .chars()
        .map(|c| if c == '/' || c.is_control() { '_' } else { c })
        .collect();
    replaced.trim().to_owned()
}

fn truncate(mut s: String) -> String {
    if s.len() > MAX_COMPONENT {
        let mut end = MAX_COMPONENT;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn vars(title: &str) -> Vars {
        Vars {
            time: Local.with_ymd_and_hms(2026, 3, 5, 7, 9, 2).unwrap(),
            title: title.into(),
            app: "zen".into(),
            mode: "area",
            width: 10,
            height: 20,
            counter: 7,
        }
    }

    #[test]
    fn user_example() {
        let out = vars("Zen").render("<yyyy>-<MM>/<title>--<yyyy>-<MM>-<dd>-(<HH>h-<mm>m)");
        assert_eq!(out, PathBuf::from("2026-03/Zen--2026-03-05-(07h-09m)"));
    }

    #[test]
    fn title_cannot_create_or_escape_directories() {
        assert_eq!(vars("../../etc").render("a/<title>"), PathBuf::from("a/.._.._etc"));
        assert_eq!(vars("..").render("<title>/x"), PathBuf::from("x"));
        assert_eq!(vars("x").render("/../../<title>"), PathBuf::from("x"));
    }

    #[test]
    fn counter_unknown_and_empty() {
        assert_eq!(vars("").render("<####>-<#>-<nope>"), PathBuf::from("0007-7-<nope>"));
        assert_eq!(vars("").render("<title>--x"), PathBuf::from("desktop--x"));
        assert_eq!(vars("").render("<nothing>/"), PathBuf::from("<nothing>/screenshot"));
    }

    #[test]
    fn long_cyrillic_title_is_cut_on_char_boundary() {
        let out = vars(&"ы".repeat(300)).render("<title>");
        assert_eq!(out.as_os_str().len(), MAX_COMPONENT);
    }
}

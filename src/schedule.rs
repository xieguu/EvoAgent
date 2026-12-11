use anyhow::{ensure, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct QuietHours {
    pub start: String,
    pub end: String,
}

impl QuietHours {
    pub fn validate(&self) -> Result<()> {
        for value in [&self.start, &self.end] {
            let b = value.as_bytes();
            ensure!(b.len() == 5 && b[2] == b':' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit)
                && &b[..2] < b"24".as_slice() && &b[3..] < b"60".as_slice(), "请使用 24 小时制 HH:MM");
        }
        ensure!(self.start != self.end, "开始和结束时间应不同");
        Ok(())
    }

    fn contains(&self, time: &str) -> bool {
        let (start, end) = (self.start.as_str(), self.end.as_str());
        if start < end { start <= time && time < end } else { time >= start || time < end }
    }

    pub fn active(&self) -> bool {
        self.contains(&Local::now().format("%H:%M").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries_use_local_minutes() {
        for (start, end, probes) in [
            ("23:00", "07:00", [("22:59", false), ("23:00", true), ("06:59", true), ("07:00", false)]),
            ("09:00", "12:00", [("08:59", false), ("09:00", true), ("11:59", true), ("12:00", false)]),
        ] {
            let window = QuietHours { start: start.into(), end: end.into() };
            assert!(window.validate().is_ok());
            for (time, expected) in probes { assert_eq!(window.contains(time), expected); }
        }
        for start in ["24:00", "7:00", "23:60", "aa:00", "07:00"] {
            assert!(QuietHours { start: start.into(), end: "07:00".into() }.validate().is_err());
        }
    }
}

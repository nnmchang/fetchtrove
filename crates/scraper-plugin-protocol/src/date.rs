//! 取得元での掲載日時([`crate::WorkSummary::published_at`]・
//! [`crate::WorkMetadata::published_at`])の解析と正規化。
//!
//! サイトによって日時の書き方はまちまち(タイムゾーン付きのISO 8601、
//! タイムゾーンの無い`YYYY-MM-DD HH:MM:SS`、日付だけ等)なので、プラグインは
//! [`PublishedAt::parse`]等で読み、[`PublishedAt`]の`to_string()`(正規形)を
//! 渡す。正規形は次のどちらか:
//!
//! - 日時: `YYYY-MM-DDTHH:MM:SS+HH:MM`(取得元が示したオフセットのまま。
//!   UTCは`Z`。秒未満は切り捨てる)
//! - 日付だけ: `YYYY-MM-DD`
//!
//! 外部のクレート(chrono等)に依存しないのは、wasmプラグインの容量を
//! 増やさないため。

use std::fmt;

/// 取得元での掲載日時(または日付)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishedAt {
    year: i32,
    month: u8,
    day: u8,
    time: Option<Time>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Time {
    hour: u8,
    minute: u8,
    second: u8,
    /// UTCからのオフセット(分)。
    offset_minutes: i16,
}

impl PublishedAt {
    /// タイムゾーン付きの日時(`2024-01-31T12:34:56.789-05:00`・`...Z`。日付と
    /// 時刻の区切りは空白でもよい)か、日付だけ(`2024-01-31`)を読む。
    /// タイムゾーンの無い日時は、いつの時点か決まらないため`None`
    /// (分かっている場合は[`Self::parse_assuming_offset`]を使う)。
    pub fn parse(raw: &str) -> Option<Self> {
        Self::parse_with(raw, None)
    }

    /// [`Self::parse`]と同じだが、タイムゾーンの無い日時は
    /// `offset_minutes`(UTCからのオフセット、分)の時刻とみなす。
    pub fn parse_assuming_offset(raw: &str, offset_minutes: i16) -> Option<Self> {
        Self::parse_with(raw, Some(offset_minutes))
    }

    /// UNIX時刻(秒)をUTCの日時にする。
    pub fn from_unix_seconds(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let rest = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            time: Some(Time {
                hour: (rest / 3600) as u8,
                minute: (rest % 3600 / 60) as u8,
                second: (rest % 60) as u8,
                offset_minutes: 0,
            }),
        }
    }

    /// 日付だけから作る(存在しない日付は`None`)。
    pub fn from_date(year: i32, month: u8, day: u8) -> Option<Self> {
        valid_date(year, month, day).then_some(Self {
            year,
            month,
            day,
            time: None,
        })
    }

    /// 取得元が示したオフセットでの日付(年・月・日)。`ComicInfo.xml`の
    /// `<Year>`/`<Month>`/`<Day>`に使う。
    pub fn date(&self) -> (i32, u8, u8) {
        (self.year, self.month, self.day)
    }

    /// 並び替え用のUNIX時刻(秒)。日付だけの場合はその日のUTCの0時とみなす。
    pub fn unix_seconds(&self) -> i64 {
        let days = days_from_civil(self.year, self.month, self.day);
        let (secs_of_day, offset) = match self.time {
            Some(t) => (
                i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second),
                i64::from(t.offset_minutes) * 60,
            ),
            None => (0, 0),
        };
        days * 86_400 + secs_of_day - offset
    }

    fn parse_with(raw: &str, naive_offset: Option<i16>) -> Option<Self> {
        let s = raw.trim();
        let (year, month, day) = parse_date(s.get(..10)?)?;
        if !valid_date(year, month, day) {
            return None;
        }
        let rest = &s[10..];
        if rest.is_empty() {
            return Some(Self {
                year,
                month,
                day,
                time: None,
            });
        }
        let rest = rest.strip_prefix(['T', 't', ' '])?;
        let hour = two_digits(rest.get(0..2)?)?;
        let minute = two_digits(rest.get(3..5)?)?;
        if rest.as_bytes().get(2) != Some(&b':') {
            return None;
        }
        // 秒は省略されることがある(`HH:MM`)。
        let (second, mut rest) = match rest.as_bytes().get(5) {
            Some(b':') => (two_digits(rest.get(6..8)?)?, &rest[8..]),
            _ => (0, &rest[5..]),
        };
        if let Some(fraction) = rest.strip_prefix('.') {
            let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            rest = &fraction[digits..];
        }
        let offset_minutes = match rest {
            "" => naive_offset?,
            "Z" | "z" => 0,
            _ => parse_offset(rest)?,
        };
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        Some(Self {
            year,
            month,
            day,
            time: Some(Time {
                hour,
                minute,
                // うるう秒は丸める(並び替え・表示に影響しない)。
                second: second.min(59),
                offset_minutes,
            }),
        })
    }
}

impl fmt::Display for PublishedAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)?;
        if let Some(t) = self.time {
            write!(f, "T{:02}:{:02}:{:02}", t.hour, t.minute, t.second)?;
            if t.offset_minutes == 0 {
                f.write_str("Z")?;
            } else {
                let sign = if t.offset_minutes < 0 { '-' } else { '+' };
                let abs = t.offset_minutes.unsigned_abs();
                write!(f, "{sign}{:02}:{:02}", abs / 60, abs % 60)?;
            }
        }
        Ok(())
    }
}

/// [`PublishedAt::parse`]して正規形にする(読めなければ`None`)。ホストが
/// プラグインから受け取った値の検証にも使う。
pub fn normalize(raw: &str) -> Option<String> {
    PublishedAt::parse(raw).map(|d| d.to_string())
}

fn parse_date(s: &str) -> Option<(i32, u8, u8)> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year = s[0..4]
        .parse()
        .ok()
        .filter(|_| s[0..4].bytes().all(|c| c.is_ascii_digit()))?;
    Some((year, two_digits(&s[5..7])?, two_digits(&s[8..10])?))
}

fn two_digits(s: &str) -> Option<u8> {
    let b = s.as_bytes();
    (b.len() == 2 && b.iter().all(u8::is_ascii_digit)).then(|| (b[0] - b'0') * 10 + (b[1] - b'0'))
}

/// `+09:00`・`-0500`・`+09`形式のオフセット(分)。
fn parse_offset(s: &str) -> Option<i16> {
    let sign: i16 = match s.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = &s[1..];
    let (hours, minutes) = match digits.len() {
        2 => (two_digits(digits)?, 0),
        4 => (two_digits(&digits[0..2])?, two_digits(&digits[2..4])?),
        5 if digits.as_bytes()[2] == b':' => (two_digits(&digits[0..2])?, two_digits(&digits[3..5])?),
        _ => return None,
    };
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(sign * (i16::from(hours) * 60 + i16::from(minutes)))
}

fn valid_date(year: i32, month: u8, day: u8) -> bool {
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days_in_month).contains(&day)
}

/// 1970-01-01からの日数(Howard Hinnantの`days_from_civil`)。
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// [`days_from_civil`]の逆。
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year as i32, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_source_offset_and_drops_fractional_seconds() {
        assert_eq!(
            normalize("2024-01-31T12:34:56.789-05:00").as_deref(),
            Some("2024-01-31T12:34:56-05:00")
        );
        assert_eq!(
            normalize("2026-10-05T06:00:00+09:00").as_deref(),
            Some("2026-10-05T06:00:00+09:00")
        );
        assert_eq!(
            normalize("2024-01-31 12:34:56Z").as_deref(),
            Some("2024-01-31T12:34:56Z")
        );
        assert_eq!(
            normalize("2024-01-31T12:34+0900").as_deref(),
            Some("2024-01-31T12:34:00+09:00")
        );
        assert_eq!(normalize(" 2024-02-29 ").as_deref(), Some("2024-02-29"));
    }

    #[test]
    fn rejects_naive_datetimes_and_invalid_values() {
        assert_eq!(normalize("2024-01-31 12:34:56"), None, "タイムゾーンが無い");
        for raw in [
            "",
            "2023-02-29",
            "2024-13-01",
            "2024-01-31T25:00:00Z",
            "2024/01/31",
            "20240131",
            "2024-01-31Tfoo",
            "2024-01-31T12:34:56+9",
        ] {
            assert_eq!(normalize(raw), None, "{raw}");
        }
    }

    #[test]
    fn naive_datetimes_can_be_read_with_an_assumed_offset() {
        let d = PublishedAt::parse_assuming_offset("2026-10-05 06:00:00", 0).unwrap();
        assert_eq!(d.to_string(), "2026-10-05T06:00:00Z");
        // オフセットが書かれていればそちらを優先する。
        let d = PublishedAt::parse_assuming_offset("2026-10-05T06:00:00+09:00", 0).unwrap();
        assert_eq!(d.to_string(), "2026-10-05T06:00:00+09:00");
    }

    #[test]
    fn unix_seconds_accounts_for_the_offset() {
        let jst = PublishedAt::parse("2026-10-05T09:00:00+09:00").unwrap();
        let utc = PublishedAt::parse("2026-10-05T00:00:00Z").unwrap();
        assert_eq!(jst.unix_seconds(), utc.unix_seconds());
        assert_eq!(PublishedAt::parse("1970-01-01").unwrap().unix_seconds(), 0);
        assert_eq!(PublishedAt::parse("1969-12-31T23:59:59Z").unwrap().unix_seconds(), -1);
    }

    #[test]
    fn from_unix_seconds_round_trips() {
        for secs in [0, 1_759_644_000, 951_782_400 /* 2000-02-29 */, -86_401] {
            let d = PublishedAt::from_unix_seconds(secs);
            assert_eq!(d.unix_seconds(), secs, "{d}");
            assert_eq!(PublishedAt::parse(&d.to_string()), Some(d));
        }
        assert_eq!(
            PublishedAt::from_unix_seconds(951_782_400).to_string(),
            "2000-02-29T00:00:00Z"
        );
    }

    #[test]
    fn date_is_the_source_local_date() {
        let d = PublishedAt::parse("2024-01-31T23:30:00-05:00").unwrap();
        assert_eq!(d.date(), (2024, 1, 31));
        assert_eq!(PublishedAt::from_date(2024, 2, 30), None);
    }
}

//! Local civil dates, TZif/POSIX timezones, and glibc LC_TIME calendar conventions.

use crate::unicode_normalization::{NormalizationForm, full_casefold, normalize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const DAYS_PER_WEEK: u32 = 7;
pub const MONTHS_PER_YEAR: u32 = 12;

const SEC_DAY: i64 = 86_400;
const MONTH_LEN: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
const LOCALE_ARCHIVE: &str = "/usr/lib/locale/locale-archive";
const LOCALE_DIR: &str = "/usr/lib/locale";
const LOCALE_ALIAS: &str = "/usr/share/locale/locale.alias";
const WEEK_ORIGIN_SUNDAY: u32 = 19_971_130;
const WEEK_ORIGIN_MONDAY: u32 = 19_971_201;

const LOCALE_CATS: [(u32, &str); 12] = [
    (0, "LC_CTYPE"), (1, "LC_NUMERIC"), (2, "LC_TIME"), (3, "LC_COLLATE"),
    (4, "LC_MONETARY"), (5, "LC_MESSAGES"), (7, "LC_PAPER"), (8, "LC_NAME"),
    (9, "LC_ADDRESS"), (10, "LC_TELEPHONE"), (11, "LC_MEASUREMENT"), (12, "LC_IDENTIFICATION"),
];

const C_ABDAY: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const C_DAY: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const C_ABMON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const C_MON: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CivilDate { pub year: i64, pub month: u32, pub day: u32 }

impl CivilDate {
    pub fn is_leap_year(y: i64) -> bool { y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) }

    pub fn month_length(y: i64, m: u32) -> u32 {
        match m { 2 if Self::is_leap_year(y) => 29, 1..=12 => MONTH_LEN[m as usize - 1], _ => 0 }
    }

    pub fn is_valid(self) -> bool { self.day >= 1 && self.day <= Self::month_length(self.year, self.month) }

    pub fn days_since_epoch(self) -> i64 {
        let y = self.year - i64::from(self.month <= 2);
        let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    pub fn from_days_since_epoch(days: i64) -> Self {
        let z = days + 719_468;
        let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Self { year: yoe + era * 400 + i64::from(month <= 2), month: month as u32, day: day as u32 }
    }

    pub fn weekday(self) -> u32 { (self.days_since_epoch() + 4).rem_euclid(7) as u32 }
    pub fn ordinal(self) -> u32 { (self.days_since_epoch() - Self { month: 1, day: 1, ..self }.days_since_epoch()) as u32 + 1 }
}

pub fn unix_now() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => {
            let d = e.duration();
            -i64::try_from(d.as_secs()).unwrap_or(i64::MAX) - i64::from(d.subsec_nanos() > 0)
        }
    }
}

pub fn local_date_now() -> CivilDate {
    let now = unix_now();
    let local = now.saturating_add(i64::from(LocalTimeZone::local().offset_at(now)));
    CivilDate::from_days_since_epoch(local.div_euclid(SEC_DAY))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PosixDate { Julian(u32), ZeroBased(u32), MonthWeek(u32, u32, u32) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PosixRule { date: PosixDate, time: i64 }

impl PosixRule {
    fn day(self, year: i64) -> i64 {
        let jan = CivilDate { year, month: 1, day: 1 }.days_since_epoch();
        match self.date {
            PosixDate::Julian(d) => jan + i64::from(d) - 1 + i64::from(CivilDate::is_leap_year(year) && d >= 60),
            PosixDate::ZeroBased(d) => jan + i64::from(d),
            PosixDate::MonthWeek(m, w, wd) => {
                let first = CivilDate { year, month: m, day: 1 };
                let mut d = 1 + (wd + 7 - first.weekday()) % 7 + (w - 1) * 7;
                while d > CivilDate::month_length(year, m) { d -= 7; }
                CivilDate { day: d, ..first }.days_since_epoch()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PosixTimeZone { standard: i32, daylight: Option<(i32, PosixRule, PosixRule)> }

struct PosixCursor<'a> { bytes: &'a [u8], at: usize }

impl PosixCursor<'_> {
    fn peek(&self) -> Option<u8> { self.bytes.get(self.at).copied() }
    fn eat(&mut self, b: u8) -> bool { let f = self.peek() == Some(b); self.at += usize::from(f); f }
    fn done(&self) -> bool { self.at == self.bytes.len() }

    fn number(&mut self) -> Option<i64> {
        let s = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) { self.at += 1; }
        let d = &self.bytes[s..self.at];
        if d.is_empty() || d.len() > 9 { return None; }
        std::str::from_utf8(d).ok()?.parse().ok()
    }

    fn name(&mut self) -> Option<()> {
        let s = self.at;
        let len = if self.eat(b'<') {
            while self.peek().is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-')) { self.at += 1; }
            let l = self.at - s - 1;
            self.eat(b'>').then_some(l)?
        } else {
            while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) { self.at += 1; }
            self.at - s
        };
        (len >= 3).then_some(())
    }

    fn offset(&mut self, max_h: i64) -> Option<i64> {
        let sign = if self.eat(b'-') { -1 } else { self.eat(b'+'); 1 };
        let h = self.number()?;
        if h > max_h { return None; }
        let mut secs = h * 3600;
        for unit in [60, 1] {
            if !self.eat(b':') { break; }
            let v = self.number()?;
            if v >= 60 { return None; }
            secs += v * unit;
        }
        Some(sign * secs)
    }

    fn rule(&mut self) -> Option<PosixRule> {
        let date = if self.eat(b'J') {
            let d = u32::try_from(self.number()?).ok()?;
            (1..=365).contains(&d).then_some(PosixDate::Julian(d))?
        } else if self.eat(b'M') {
            let m = u32::try_from(self.number()?).ok()?;
            self.eat(b'.').then_some(())?;
            let w = u32::try_from(self.number()?).ok()?;
            self.eat(b'.').then_some(())?;
            let wd = u32::try_from(self.number()?).ok()?;
            ((1..=12).contains(&m) && (1..=5).contains(&w) && wd < 7).then_some(PosixDate::MonthWeek(m, w, wd))?
        } else {
            let d = u32::try_from(self.number()?).ok()?;
            (d <= 365).then_some(PosixDate::ZeroBased(d))?
        };
        let time = if self.eat(b'/') { self.offset(167)? } else { 7200 };
        Some(PosixRule { date, time })
    }
}

impl PosixTimeZone {
    fn parse(text: &str) -> Option<Self> {
        let mut c = PosixCursor { bytes: text.as_bytes(), at: 0 };
        c.name()?;
        let std_off = -c.offset(24)?;
        if c.done() { return Some(Self { standard: i32::try_from(std_off).ok()?, daylight: None }); }
        c.name()?;
        let dst_off = match c.peek() {
            Some(b) if b.is_ascii_digit() || matches!(b, b'+' | b'-') => -c.offset(24)?,
            _ => std_off + 3600,
        };
        let mut rules = if c.done() { PosixCursor { bytes: b"M3.2.0,M11.1.0", at: 0 } }
            else { c.eat(b',').then_some(())?; c };
        let start = rules.rule()?;
        rules.eat(b',').then_some(())?;
        let end = rules.rule()?;
        rules.done().then_some(Self { standard: i32::try_from(std_off).ok()?, daylight: Some((i32::try_from(dst_off).ok()?, start, end)) })
    }

    fn offset_at(&self, secs: i64) -> i32 {
        let Some((dst, start, end)) = self.daylight else { return self.standard; };
        let yr = CivilDate::from_days_since_epoch(secs.saturating_add(i64::from(self.standard)).div_euclid(SEC_DAY)).year;
        let begin = start.day(yr) * SEC_DAY + start.time - i64::from(self.standard);
        let finish = end.day(yr) * SEC_DAY + end.time - i64::from(dst);
        let inside = if begin < finish { secs >= begin && secs < finish } else { secs < finish || secs >= begin };
        if inside { dst } else { self.standard }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalTimeZone { transitions: Vec<(i64, i32)>, initial: i32, rule: Option<PosixTimeZone> }

impl LocalTimeZone {
    pub fn utc() -> Self { Self { transitions: Vec::new(), initial: 0, rule: None } }

    pub fn local() -> Self {
        match std::env::var("TZ") {
            Ok(id) => Self::from_identifier(Some(&id)),
            Err(std::env::VarError::NotUnicode(_)) => Self::utc(),
            Err(std::env::VarError::NotPresent) => Self::from_identifier(None),
        }
    }

    pub fn from_identifier(identifier: Option<&str>) -> Self {
        if identifier == Some("UTC") { return Self::utc(); }
        let path = match identifier {
            None => PathBuf::from("/etc/localtime"),
            Some(name) => {
                let n = name.strip_prefix(':').unwrap_or(name);
                if Path::new(n).is_absolute() { PathBuf::from(n) }
                else { std::env::var_os("TZDIR").map_or_else(|| PathBuf::from("/usr/share/zoneinfo"), PathBuf::from).join(n) }
            }
        };
        if let Some(z) = read_limited(&path, 1 << 20).and_then(|b| parse_tzif(&b)) { return z; }
        identifier.and_then(PosixTimeZone::parse)
            .map_or_else(Self::utc, |r| Self { transitions: Vec::new(), initial: r.standard, rule: Some(r) })
    }

    pub fn offset_at(&self, secs: i64) -> i32 {
        let after = self.transitions.last().is_none_or(|(last, _)| secs >= *last);
        if let Some(r) = self.rule.filter(|_| after) { return r.offset_at(secs); }
        match self.transitions.partition_point(|(at, _)| *at <= secs) {
            0 => self.initial,
            i => self.transitions[i - 1].1,
        }
    }
}

fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    File::open(path).and_then(|f| f.take(limit).read_to_end(&mut b)).ok()?;
    Some(b)
}

fn tzif_counts(h: &[u8]) -> Option<[usize; 6]> {
    if h.get(..4)? != b"TZif" { return None; }
    let mut c = [0; 6];
    for (i, slot) in c.iter_mut().enumerate() {
        *slot = u32::from_be_bytes(h.get(20 + i * 4..24 + i * 4)?.try_into().ok()?) as usize;
    }
    Some(c)
}

fn tzif_len([isut, isstd, leap, time, kind, chars]: [usize; 6], tb: usize) -> usize {
    time * tb + time + kind * 6 + chars + leap * (tb + 4) + isstd + isut
}

fn parse_tzif(bytes: &[u8]) -> Option<LocalTimeZone> {
    let v1 = tzif_counts(bytes)?;
    let v1_len = tzif_len(v1, 4);
    let ver = *bytes.get(4)?;
    let (start, counts, tb) = if ver >= b'2' {
        (88 + v1_len, tzif_counts(bytes.get(44 + v1_len..)?)?, 8)
    } else { (44, v1, 4) };
    let [_, _, _, nt, ntype, _] = counts;
    let blen = tzif_len(counts, tb);
    let data = bytes.get(start..start + blen)?;
    let (types_at, infos_at) = (nt * tb, nt * tb + nt);
    let off_of = |i: usize| -> Option<i32> {
        let a = infos_at + i * 6;
        Some(i32::from_be_bytes(data.get(a..a + 4)?.try_into().ok()?))
    };
    let mut tr = Vec::with_capacity(nt);
    for i in 0..nt {
        let raw = data.get(i * tb..(i + 1) * tb)?;
        let at = if tb == 8 { i64::from_be_bytes(raw.try_into().ok()?) } else { i64::from(i32::from_be_bytes(raw.try_into().ok()?)) };
        let k = usize::from(*data.get(types_at + i)?);
        if k >= ntype { return None; }
        tr.push((at, off_of(k)?));
    }
    let rule = if ver >= b'2' {
        let ft = bytes.get(start + blen..)?.strip_prefix(b"\n")?;
        let end = ft.iter().position(|&b| b == b'\n')?;
        std::str::from_utf8(&ft[..end]).ok().filter(|s| !s.is_empty()).and_then(PosixTimeZone::parse)
    } else { None };
    Some(LocalTimeZone { transitions: tr, initial: if ntype > 0 { off_of(0)? } else { 0 }, rule })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocaleTime {
    pub abbreviated_days: [String; 7],
    pub days: [String; 7],
    pub abbreviated_months: [String; 12],
    pub months: [String; 12],
    pub standalone_abbreviated_months: [String; 12],
    pub standalone_months: [String; 12],
    pub date_format: String,
    pub week_origin: u32,
    pub first_weekday: u8,
}

impl Default for LocaleTime { fn default() -> Self { Self::c_locale() } }

impl LocaleTime {
    pub fn c_locale() -> Self {
        Self {
            abbreviated_days: C_ABDAY.map(str::to_owned), days: C_DAY.map(str::to_owned),
            abbreviated_months: C_ABMON.map(str::to_owned), months: C_MON.map(str::to_owned),
            standalone_abbreviated_months: C_ABMON.map(str::to_owned), standalone_months: C_MON.map(str::to_owned),
            date_format: "%m/%d/%y".to_owned(), week_origin: WEEK_ORIGIN_SUNDAY, first_weekday: 1,
        }
    }

    pub fn environment_locale_loads() -> bool {
        let s = LocaleSearch::from_env();
        LOCALE_CATS.iter().all(|&(cat, name)| {
            let loc = env_locale(name);
            loc == "C" || loc == "POSIX" || s.locate(cat, name, &loc).is_some()
        })
    }

    pub fn from_environment() -> Self {
        let s = LocaleSearch::from_env();
        let mut time = None;
        for (cat, name) in LOCALE_CATS {
            let loc = env_locale(name);
            if loc == "C" || loc == "POSIX" { continue; }
            let Some(src) = s.locate(cat, name, &loc) else { return Self::c_locale(); };
            if cat == 2 { time = Some(src); }
        }
        time.and_then(|src| s.read(&src)).and_then(|b| parse_lc_time(&b)).unwrap_or_else(Self::c_locale)
    }

    pub fn week_start(&self) -> u32 {
        (i64::from(self.week_origin == WEEK_ORIGIN_MONDAY) + i64::from(self.first_weekday) - 1).rem_euclid(7) as u32
    }

    pub fn format_date(&self, format: &str, date: CivilDate) -> String {
        let mut out = String::new();
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' { out.push(c); continue; }
            let (mut seq, mut pad, mut upper) = (String::from('%'), None, false);
            while let Some(f) = chars.next_if(|f| matches!(f, '-' | '_' | '0' | '^' | '#')) {
                seq.push(f);
                match f { '-' => pad = Some(None), '_' => pad = Some(Some(' ')), '0' => pad = Some(Some('0')), '^' => upper = true, _ => {} }
            }
            let mut width = None;
            while let Some(d) = chars.next_if(char::is_ascii_digit) {
                seq.push(d);
                width = Some(width.unwrap_or(0) * 10 + d.to_digit(10).unwrap_or(0) as usize);
            }
            let alt = chars.next_if(|m| matches!(m, 'E' | 'O')).is_some_and(|m| { seq.push(m); m == 'O' });
            let Some(conv) = chars.next() else { out.push_str(&seq); break; };
            let wd = date.weekday() as usize;
            let mo = date.month as usize - 1;
            enum F { T(String), N(i64, usize, char) }
            let field = match conv {
                'a' => Some(F::T(self.abbreviated_days[wd].clone())),
                'A' => Some(F::T(self.days[wd].clone())),
                'b' | 'h' => Some(F::T(if alt { &self.standalone_abbreviated_months } else { &self.abbreviated_months }[mo].clone())),
                'B' => Some(F::T(if alt { &self.standalone_months } else { &self.months }[mo].clone())),
                'd' => Some(F::N(date.day.into(), 2, '0')), 'e' => Some(F::N(date.day.into(), 2, ' ')),
                'm' => Some(F::N(date.month.into(), 2, '0')), 'y' => Some(F::N(date.year.rem_euclid(100), 2, '0')),
                'C' => Some(F::N(date.year.div_euclid(100), 2, '0')), 'Y' => Some(F::N(date.year, 1, '0')),
                'j' => Some(F::N(date.ordinal().into(), 3, '0')), 'u' => Some(F::N(((wd + 6) % 7 + 1) as i64, 1, '0')),
                'w' => Some(F::N(wd as i64, 1, '0')), 'H' | 'M' | 'S' => Some(F::N(0, 2, '0')),
                'D' => Some(F::T(self.format_date("%m/%d/%y", date))), 'F' => Some(F::T(self.format_date("%Y-%m-%d", date))),
                'x' => Some(F::T(self.format_date(&self.date_format, date))), 'n' => Some(F::T("\n".into())),
                't' => Some(F::T("\t".into())), '%' => Some(F::T("%".into())), _ => None,
            };
            let text = match field {
                Some(F::T(t)) => pad_field(t, width, pad.flatten(), false),
                Some(F::N(v, d, fill)) => { let fl = pad.unwrap_or(Some(fill)); pad_field(v.to_string(), width.or(fl.map(|_| d)), fl, true) }
                None => { seq.push(conv); seq }
            };
            out.push_str(&if upper { text.to_uppercase() } else { text });
        }
        out
    }

    pub fn parse_date(&self, text: &str) -> Option<CivilDate> {
        if text.is_empty() || text.len() > 200 { return None; }
        let probe = self.tokens(&self.format_date("%x", CivilDate { year: 1976, month: 7, day: 4 }), false);
        let (mut order, mut twodigit, mut era_adj) = ([0u8, 1, 2], false, 0i64); // 0=D, 1=M, 2=Y
        for (slot, &v) in order.iter_mut().zip(probe.1.iter().take(probe.0)) {
            *slot = match v { 7 => 1, 4 => 0, 76 => { twodigit = true; 2 } 1976 => 2, x => { era_adj = 1976 - x as i64; 2 } };
        }
        let conv_y = |y: u64| if twodigit && y < 100 { if y < 30 { 2000 + y } else { 1900 + y } } else { y };
        let (cnt, n, mon) = self.tokens(text, true);
        let (mut day, mut month, mut year) = (0u64, 0u64, 0u64);
        match cnt {
            4 => return None,
            2 | 3 => {
                let (mut i, mut f) = (0, 0);
                while i < cnt && f < 3 {
                    match order[f] {
                        1 if cnt == 2 && mon.is_some() => { month = mon.unwrap_or(0); f += 1; continue; }
                        1 => month = n[i],
                        0 if cnt == 2 && mon.is_none() => { day = 1; f += 1; continue; }
                        0 => day = n[i],
                        _ => year = conv_y(u64::try_from(n[i] as i64 + era_adj).unwrap_or(0)),
                    }
                    i += 1; f += 1;
                }
                if cnt == 3 && !valid_dmy(day, month, year) {
                    (year, month, day) = (n[0], n[1], n[2]);
                    if twodigit && year < 100 { year = 0; }
                } else if cnt == 2 && month == 0 { month = mon.unwrap_or(0); }
            }
            1 => match mon {
                Some(m) => (month, day, year) = (m, 1, n[0]),
                None => { month = (n[0] / 100) % 100; day = n[0] % 100; year = conv_y(n[0] / 10_000); }
            },
            _ => {}
        }
        (year < 8000 && valid_dmy(day, month, year)).then_some(CivilDate { year: year as i64, month: month as u32, day: day as u32 })
    }

    fn tokens(&self, text: &str, months: bool) -> (usize, [u64; 3], Option<u64>) {
        let b = text.as_bytes();
        let (mut cnt, mut nums, mut at) = (0usize, [0u64; 3], 0usize);
        while at < b.len() && cnt < 4 {
            let s = at;
            while at < b.len() && b[at].is_ascii_digit() && at - s < 10 { at += 1; }
            if at > s {
                if let Some(slot) = nums.get_mut(cnt) { *slot = text[s..at].parse().unwrap_or(0); }
                cnt += 1;
            }
            if at >= b.len() { break; }
            at += 1;
        }
        let mon = if months && cnt < 3 {
            let fold = |s: &str| normalize(&full_casefold(s), NormalizationForm::Nfkc);
            let hay = fold(text);
            (0..12).find_map(|i| {
                [&self.months[i], &self.standalone_months[i], &self.abbreviated_months[i], &self.standalone_abbreviated_months[i]]
                    .into_iter().filter(|n| !n.is_empty()).any(|n| hay.contains(&fold(n))).then_some(i as u64 + 1)
            })
        } else { None };
        (cnt, nums, mon)
    }
}

fn pad_field(text: String, width: Option<usize>, fill: Option<char>, is_num: bool) -> String {
    let w = if fill.is_none() && is_num { 0 } else { width.unwrap_or(0) };
    let fl = fill.unwrap_or(' ');
    let len = text.chars().count();
    if len >= w { return text; }
    let neg = fl == '0' && text.starts_with('-');
    let mut p = String::with_capacity(w);
    if neg { p.push('-'); }
    p.extend(std::iter::repeat_n(fl, w - len));
    p.push_str(if neg { &text[1..] } else { &text });
    p
}

fn valid_dmy(d: u64, m: u64, y: u64) -> bool {
    let (Ok(day), Ok(month), Ok(year)) = (u32::try_from(d), u32::try_from(m), i64::try_from(y)) else { return false; };
    year >= 1 && year <= i64::from(u16::MAX) && CivilDate { year, month, day }.is_valid()
}

fn env_locale(cat: &str) -> String {
    ["LC_ALL", cat, "LANG"].into_iter().filter_map(std::env::var_os).find(|v| !v.is_empty())
        .map_or_else(|| "C".to_owned(), |v| v.to_string_lossy().into_owned())
}

fn valid_locale_name(n: &str) -> bool {
    n.len() <= 255 && !n.contains("/../") && n != ".." && !n.starts_with("../") && !n.ends_with("/..") && (!n.contains('/') || n.starts_with('/'))
}

fn normalize_codeset(cs: &str) -> String {
    let k: String = cs.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    if k.chars().all(|c| c.is_ascii_digit()) { format!("iso{k}") } else { k }
}

struct LocaleParts<'a> { lang: &'a str, terr: Option<&'a str>, cs: Option<&'a str>, mod_: Option<&'a str> }

impl<'a> LocaleParts<'a> {
    fn split(n: &'a str) -> Self {
        let (r, mod_) = n.split_once('@').map_or((n, None), |(a, b)| (a, Some(b)));
        let (r, cs) = r.split_once('.').map_or((r, None), |(a, b)| (a, Some(b).filter(|s| !s.is_empty())));
        let (lang, terr) = r.split_once('_').map_or((r, None), |(a, b)| (a, Some(b)));
        Self { lang, terr, cs, mod_ }
    }
    fn join(&self, t: bool, cs: Option<&str>, m: bool) -> String {
        let mut s = self.lang.to_owned();
        if let Some(v) = self.terr.filter(|_| t) { s.push('_'); s.push_str(v); }
        if let Some(v) = cs { s.push('.'); s.push_str(v); }
        if let Some(v) = self.mod_.filter(|_| m) { s.push('@'); s.push_str(v); }
        s
    }
    fn variants(&self) -> Vec<String> {
        let norm = self.cs.map(normalize_codeset).filter(|n| Some(n.as_str()) != self.cs);
        let mask = u8::from(norm.is_some()) | (u8::from(self.cs.is_some()) << 1) | (u8::from(self.terr.is_some()) << 2) | (u8::from(self.mod_.is_some()) << 3);
        (0..=mask).rev().filter(|b| b & !mask == 0 && b & 3 != 3).map(|b| {
            let cs = match b & 3 { 2 => self.cs, 1 => norm.as_deref(), _ => None };
            self.join(b & 4 != 0, cs, b & 8 != 0)
        }).collect()
    }
}

enum LocaleSource { Archive { offset: u64, length: usize }, File(PathBuf) }

struct LocaleSearch { dirs: Vec<PathBuf>, use_archive: bool, aliases: Option<crate::localization::LocaleAliases> }

impl LocaleSearch {
    fn from_env() -> Self {
        let lp = std::env::var_os("LOCPATH").filter(|v| !v.is_empty());
        let dirs = lp.as_ref().map_or_else(|| vec![PathBuf::from(LOCALE_DIR)], |v| std::env::split_paths(v).filter(|p| !p.as_os_str().is_empty()).collect());
        let aliases = read_limited(Path::new(LOCALE_ALIAS), 1 << 20).map(|b| crate::localization::LocaleAliases::from_bytes(&b));
        Self { dirs, use_archive: lp.is_none(), aliases }
    }

    fn locate(&self, cat: u32, cat_name: &str, name: &str) -> Option<LocaleSource> {
        if !valid_locale_name(name) { return None; }
        if name.starts_with('/') { return cat_file(Path::new(name), cat_name).map(LocaleSource::File); }
        let alias = self.aliases.as_ref().and_then(|a| a.expand(name.as_bytes())).and_then(|v| String::from_utf8(v.to_vec()).ok());
        if self.use_archive {
            for cand in std::iter::once(name).chain(alias.as_deref()) {
                if let Some(src) = archive_lookup(cat, cand) { return Some(src); }
            }
        }
        for var in LocaleParts::split(alias.as_deref().unwrap_or(name)).variants() {
            for dir in &self.dirs {
                if let Some(p) = cat_file(&dir.join(&var), cat_name) { return Some(LocaleSource::File(p)); }
            }
        }
        None
    }

    fn read(&self, src: &LocaleSource) -> Option<Vec<u8>> {
        match src {
            LocaleSource::File(p) => read_limited(p, 1 << 22),
            LocaleSource::Archive { offset, length } => read_at(&mut File::open(LOCALE_ARCHIVE).ok()?, *offset, *length),
        }
    }
}

fn cat_file(loc: &Path, name: &str) -> Option<PathBuf> {
    let p = loc.join(name);
    let m = std::fs::metadata(&p).ok()?;
    if m.is_dir() {
        let inner = p.join(format!("SYS_{name}"));
        return std::fs::metadata(&inner).ok().filter(std::fs::Metadata::is_file).map(|_| inner);
    }
    m.is_file().then_some(p)
}

fn read_at(f: &mut File, off: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = vec![0; len];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

fn word_at(b: &[u8], i: usize) -> Option<u32> {
    let a = i.checked_mul(4)?;
    Some(u32::from_ne_bytes(b.get(a..a + 4)?.try_into().ok()?))
}

fn archive_lookup(cat: u32, name: &str) -> Option<LocaleSource> {
    let parts = LocaleParts::split(name);
    let norm = parts.cs.map(normalize_codeset);
    let name = parts.join(true, norm.as_deref(), true);
    let mut f = File::open(LOCALE_ARCHIVE).ok()?;
    let hdr = read_at(&mut f, 0, 56)?;
    if word_at(&hdr, 0)? != 0xde02_0109 { return None; }
    let (t_off, t_sz, s_off, s_used) = (u64::from(word_at(&hdr, 2)?), word_at(&hdr, 4)? as usize, word_at(&hdr, 5)? as usize, word_at(&hdr, 6)? as usize);
    let t_bytes = t_sz.checked_mul(12)?;
    if t_bytes > (1 << 24) || s_used > (1 << 24) { return None; }
    let (tbl, strs) = (read_at(&mut f, t_off, t_bytes)?, read_at(&mut f, s_off as u64, s_used)?);
    let rec = (0..t_sz).find_map(|e| {
        let (no, ro) = (word_at(&tbl, e * 3 + 1)? as usize, word_at(&tbl, e * 3 + 2)?);
        let tail = strs.get(no.checked_sub(s_off)?..)?;
        let end = tail.iter().position(|&x| x == 0)?;
        (no != 0 && &tail[..end] == name.as_bytes()).then_some(ro)
    })?;
    let slots = read_at(&mut f, u64::from(rec), 108)?;
    let (offset, length) = (u64::from(word_at(&slots, 1 + cat as usize * 2)?), word_at(&slots, 2 + cat as usize * 2)? as usize);
    (length > 0 && length <= (1 << 22)).then_some(LocaleSource::Archive { offset, length })
}

fn parse_lc_time(blob: &[u8]) -> Option<LocaleTime> {
    if word_at(blob, 0)? != 0x2003_1115 ^ 2 { return None; }
    let count = word_at(blob, 1)? as usize;
    let off = |i: usize| (i < count).then(|| word_at(blob, 2 + i)).flatten().map(|v| v as usize);
    let wide = |i: usize| -> Option<String> {
        let mut s = String::new();
        for c in blob.get(off(i)?..)?.chunks_exact(4) {
            let v = u32::from_ne_bytes(c.try_into().ok()?);
            if v == 0 { return Some(s); }
            s.push(char::from_u32(v)?);
        }
        None
    };
    let arr7 = |base: usize| -> Option<[String; 7]> {
        let mut a: [String; 7] = Default::default();
        for (i, s) in a.iter_mut().enumerate() { *s = wide(base + i)?; }
        Some(a)
    };
    let arr12 = |base: usize| -> Option<[String; 12]> {
        let mut a: [String; 12] = Default::default();
        for (i, s) in a.iter_mut().enumerate() { *s = wide(base + i)?; }
        Some(a)
    };
    let (abmon, mon) = (arr12(66)?, arr12(78)?);
    let (sabmon, smon) = if count >= 159 { (arr12(147)?, arr12(123)?) } else { (abmon.clone(), mon.clone()) };
    let wo_off = off(102)?;
    Some(LocaleTime {
        abbreviated_days: arr7(52)?, days: arr7(59)?, abbreviated_months: abmon, months: mon,
        standalone_abbreviated_months: sabmon, standalone_months: smon, date_format: wide(93)?,
        week_origin: u32::from_ne_bytes(blob.get(wo_off..wo_off + 4)?.try_into().ok()?),
        first_weekday: *blob.get(off(104)?)?,
    })
}

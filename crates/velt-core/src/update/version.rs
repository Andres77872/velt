use std::{cmp::Ordering, fmt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let (without_build, build) = match without_v.split_once('+') {
            Some((left, right)) => (left, Some(right)),
            None => (without_v, None),
        };
        if let Some(build) = build
            && (build.is_empty()
                || build.split('.').any(|part| {
                    part.is_empty()
                        || !part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
        let (core, pre) = match without_build.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (without_build, None),
        };
        if let Some(pre) = pre
            && (pre.is_empty()
                || pre.split('.').any(|part| {
                    part.is_empty()
                        || !part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
        let mut parts = core.split('.');
        let major = parse_numeric_part(parts.next()?)?;
        let minor = parse_numeric_part(parts.next()?)?;
        let patch = parse_numeric_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre: pre.map(str::to_owned),
        })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| compare_prerelease(self.pre.as_deref(), other.pre.as_deref()))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: Option<&str>, right: Option<&str>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let mut a_parts = a.split('.');
            let mut b_parts = b.split('.');
            loop {
                match (a_parts.next(), b_parts.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(x), Some(y)) if x == y => continue,
                    (Some(x), Some(y)) => {
                        let x_num = parse_numeric_part(x);
                        let y_num = parse_numeric_part(y);
                        return match (x_num, y_num) {
                            (Some(xn), Some(yn)) => xn.cmp(&yn),
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => x.cmp(y),
                        };
                    }
                }
            }
        }
    }
}

pub fn normalize_version(raw: &str) -> Option<String> {
    SemVer::parse(raw).map(|v| v.to_string())
}

/// Stable-channel comparison: only returns `true` when `remote` is a non-prerelease
/// version strictly greater than `current`. Never allows downgrades.
pub fn is_update_available(current: &str, remote: &str) -> bool {
    let (Some(current), Some(remote)) = (SemVer::parse(current), SemVer::parse(remote)) else {
        return false;
    };
    !remote.is_prerelease() && remote > current
}

pub fn is_check_due(last_checked_at: Option<u64>, now_epoch: u64, interval_secs: u64) -> bool {
    let Some(last) = last_checked_at else {
        return true;
    };
    if last > now_epoch {
        return true;
    }
    now_epoch - last >= interval_secs
}

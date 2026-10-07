//! Versions as the Python node orders and ranges them (host.py's version_key, manifest.py's VERSION
//! and in_range), so both nodes pick the same installed version.

use std::cmp::Ordering;

/// `MAJOR.MINOR.PATCH`, an optional `-pre` and `+build`, no leading zeros (manifest.py's VERSION). It
/// names a folder, so it's never a path.
pub fn valid(v: &str) -> bool {
    let (core, rest) = match v.find(['-', '+']) {
        Some(i) => (&v[..i], &v[i..]),
        None => (v, ""),
    };
    let nums: Vec<&str> = core.split('.').collect();
    let num_ok =
        |n: &&str| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && (n.len() == 1 || !n.starts_with('0'));
    if nums.len() != 3 || !nums.iter().all(num_ok) {
        return false;
    }
    let tail_ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    match rest.split_once('+') {
        _ if rest.is_empty() => true,
        Some((pre, build)) => (pre.is_empty() || (pre.starts_with('-') && tail_ok(&pre[1..]))) && tail_ok(build),
        None => rest.starts_with('-') && tail_ok(&rest[1..]),
    }
}

fn key(v: &str) -> (Vec<u64>, bool, String) {
    let no_build = v.split('+').next().unwrap_or("");
    let (main, pre) = no_build.split_once('-').unwrap_or((no_build, ""));
    (main.split('.').map(|x| x.parse().unwrap_or(0)).collect(), pre.is_empty(), pre.to_string())
}

/// 0.10.0 after 0.9.2, and a pre-release (0.6.0-rc1) before its release.
pub fn cmp(a: &str, b: &str) -> Ordering {
    key(a).cmp(&key(b))
}

fn triple(v: &str) -> Option<[u64; 3]> {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let mut out = [0u64; 3];
    for (i, n) in core.split('.').enumerate() {
        if i > 2 {
            return None;
        }
        out[i] = n.trim().parse().ok()?;
    }
    Some(out)
}

/// Whether `version` meets a range like `>=0.4,<1` or `==0.3.0`. A range that can't be read is
/// None: the node then runs the newest (as the Python node's `_in`).
pub fn in_range(version: &str, spec: &str) -> Option<bool> {
    let v = triple(version)?;
    for part in spec.split(',') {
        let part = part.trim();
        let (op, bound) = ["==", ">=", "<=", ">", "<"].iter().find_map(|op| part.strip_prefix(op).map(|b| (*op, b)))?;
        let bound = triple(bound.trim())?;
        let ok = match op {
            "==" => v == bound,
            ">=" => v >= bound,
            "<=" => v <= bound,
            ">" => v > bound,
            _ => v < bound,
        };
        if !ok {
            return Some(false);
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_folder_names_never_paths() {
        for ok in ["0.1.0", "10.20.30", "0.6.0-rc1", "1.0.0+build.5", "1.0.0-rc.1+b"] {
            assert!(valid(ok), "{ok}");
        }
        for bad in ["../x", "0.1", "01.0.0", "0.1.0-", "0.1.0+", "0.1.0/..", "", "a.b.c"] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn ordering_matches_the_python_node() {
        let mut v = vec!["0.10.0", "0.9.2", "0.6.0", "0.6.0-rc1", "0.9.10"];
        v.sort_by(|a, b| cmp(a, b));
        assert_eq!(v, ["0.6.0-rc1", "0.6.0", "0.9.2", "0.9.10", "0.10.0"]);
    }

    #[test]
    fn ranges() {
        assert_eq!(in_range("0.4.2", ">=0.4,<1"), Some(true));
        assert_eq!(in_range("1.0.0", ">=0.4,<1"), Some(false));
        assert_eq!(in_range("0.3.0", "==0.3.0"), Some(true));
        assert_eq!(in_range("0.3.1", "==0.3.0"), Some(false));
        assert_eq!(in_range("0.3.0", "~0.3"), None);
    }
}

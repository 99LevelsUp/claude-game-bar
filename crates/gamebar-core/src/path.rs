//! Node's `path` module for the platform a render runs for.
//!
//! The core never asks the host operating system how paths look: a render recorded on Windows
//! must name the same files, with the same separators, when it is replayed on a Linux runner.
//! The functions follow Node's own `path.win32` and `path.posix` algorithms.

/// The platform a render runs for, as Node's `process.platform` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Win32,
    Linux,
}

impl Platform {
    pub fn from_name(name: &str) -> Platform {
        if name == "win32" {
            Platform::Win32
        } else {
            Platform::Linux
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Platform::Win32 => "win32",
            Platform::Linux => "linux",
        }
    }
    /// The platform this binary runs on.
    pub fn host() -> Platform {
        if cfg!(windows) {
            Platform::Win32
        } else {
            Platform::Linux
        }
    }
}

/// Node's `path` for one platform, with the current directory `resolve` starts from.
#[derive(Clone, Debug)]
pub struct Paths {
    pub platform: Platform,
    pub cwd: String,
}

fn is_sep(platform: Platform, c: char) -> bool {
    c == '/' || (platform == Platform::Win32 && c == '\\')
}

/// Node's normalizeString: resolves `.` and `..` segments of a path without its root.
fn normalize_string(path: &str, allow_above_root: bool, sep: char, platform: Platform) -> String {
    let p: Vec<char> = path.chars().collect();
    let mut res: Vec<char> = Vec::new();
    let mut last_segment_length: isize = 0;
    let mut last_slash: isize = -1;
    let mut dots: i32 = 0;
    let mut code = '\0';
    let last_index_of =
        |r: &[char]| -> isize { r.iter().rposition(|c| *c == sep).map_or(-1, |i| i as isize) };
    let mut i: usize = 0;
    while i <= p.len() {
        if i < p.len() {
            code = p[i];
        } else if is_sep(platform, code) {
            break;
        } else {
            code = '/';
        }
        if is_sep(platform, code) {
            if last_slash == i as isize - 1 || dots == 1 {
                // a repeated separator or a "." segment: nothing to add
            } else if dots == 2 {
                let n = res.len();
                if n < 2 || last_segment_length != 2 || res[n - 1] != '.' || res[n - 2] != '.' {
                    if n > 2 {
                        let idx = last_index_of(&res);
                        if idx == -1 {
                            res.clear();
                            last_segment_length = 0;
                        } else {
                            res.truncate(idx as usize);
                            last_segment_length = res.len() as isize - 1 - last_index_of(&res);
                        }
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    } else if n != 0 {
                        res.clear();
                        last_segment_length = 0;
                        last_slash = i as isize;
                        dots = 0;
                        i += 1;
                        continue;
                    }
                }
                if allow_above_root {
                    if !res.is_empty() {
                        res.push(sep);
                    }
                    res.extend(['.', '.']);
                    last_segment_length = 2;
                }
            } else {
                if !res.is_empty() {
                    res.push(sep);
                }
                res.extend(&p[(last_slash + 1) as usize..i]);
                last_segment_length = i as isize - last_slash - 1;
            }
            last_slash = i as isize;
            dots = 0;
        } else if code == '.' && dots != -1 {
            dots += 1;
        } else {
            dots = -1;
        }
        i += 1;
    }
    res.into_iter().collect()
}

impl Paths {
    pub fn new(platform: Platform, cwd: impl Into<String>) -> Paths {
        Paths {
            platform,
            cwd: cwd.into(),
        }
    }

    pub fn sep(&self) -> char {
        match self.platform {
            Platform::Win32 => '\\',
            Platform::Linux => '/',
        }
    }

    /// The length of a Windows path's root (`C:\`, `\\server\share\`, `\`) and whether it is
    /// absolute, plus its device part.
    fn win_root(path: &str) -> (usize, bool, String) {
        let c: Vec<char> = path.chars().collect();
        if c.is_empty() {
            return (0, false, String::new());
        }
        let sep = |ch: char| ch == '/' || ch == '\\';
        if c.len() == 1 {
            return if sep(c[0]) {
                (1, true, String::new())
            } else {
                (0, false, String::new())
            };
        }
        if sep(c[0]) {
            if sep(c[1]) {
                // UNC: \\server\share
                let mut j = 2;
                let last = j;
                while j < c.len() && !sep(c[j]) {
                    j += 1;
                }
                if j < c.len() && j != last {
                    let first_part: String = c[last..j].iter().collect();
                    while j < c.len() && sep(c[j]) {
                        j += 1;
                    }
                    let last2 = j;
                    if j < c.len() && j != last2 {
                        // unreachable shape kept simple
                    }
                    while j < c.len() && !sep(c[j]) {
                        j += 1;
                    }
                    if j == c.len() {
                        let share: String = c[last2..].iter().collect();
                        return (j, true, format!("\\\\{first_part}\\{share}"));
                    }
                    if j != last2 {
                        let share: String = c[last2..j].iter().collect();
                        return (j, true, format!("\\\\{first_part}\\{share}"));
                    }
                }
                return (1, true, String::new());
            }
            return (1, true, String::new());
        }
        if c[0].is_ascii_alphabetic() && c[1] == ':' {
            let device: String = c[..2].iter().collect();
            if c.len() > 2 && sep(c[2]) {
                return (3, true, device);
            }
            return (2, false, device);
        }
        (0, false, String::new())
    }

    pub fn is_absolute(&self, path: &str) -> bool {
        match self.platform {
            Platform::Linux => path.starts_with('/'),
            Platform::Win32 => {
                let c: Vec<char> = path.chars().collect();
                if c.is_empty() {
                    return false;
                }
                if c[0] == '/' || c[0] == '\\' {
                    return true;
                }
                c.len() > 2
                    && c[0].is_ascii_alphabetic()
                    && c[1] == ':'
                    && (c[2] == '/' || c[2] == '\\')
            }
        }
    }

    /// `path.normalize`
    pub fn normalize(&self, path: &str) -> String {
        if path.is_empty() {
            return ".".into();
        }
        match self.platform {
            Platform::Linux => {
                let abs = path.starts_with('/');
                let trailing = path.ends_with('/');
                let mut p = normalize_string(path, !abs, '/', Platform::Linux);
                if p.is_empty() {
                    if abs {
                        return "/".into();
                    }
                    return if trailing { "./".into() } else { ".".into() };
                }
                if trailing {
                    p.push('/');
                }
                if abs { format!("/{p}") } else { p }
            }
            Platform::Win32 => {
                let (root_end, is_abs, device) = Self::win_root(path);
                let rest: String = path.chars().skip(root_end).collect();
                let trailing = path.ends_with('/') || path.ends_with('\\');
                let mut tail = normalize_string(&rest, !is_abs, '\\', Platform::Win32);
                if tail.is_empty() && !is_abs {
                    tail = ".".into();
                }
                if !tail.is_empty() && trailing {
                    tail.push('\\');
                }
                if is_abs {
                    format!("{device}\\{tail}")
                } else {
                    format!("{device}{tail}")
                }
            }
        }
    }

    /// `path.join(...parts)`
    pub fn join(&self, parts: &[&str]) -> String {
        let joined: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
        if joined.is_empty() {
            return ".".into();
        }
        let sep = if self.platform == Platform::Win32 {
            "\\"
        } else {
            "/"
        };
        self.normalize(&joined.join(sep))
    }

    /// `path.resolve(...parts)` from `self.cwd`.
    pub fn resolve(&self, parts: &[&str]) -> String {
        let mut acc = String::new();
        for p in parts.iter().rev() {
            if p.is_empty() {
                continue;
            }
            acc = if acc.is_empty() {
                p.to_string()
            } else {
                format!("{p}{}{acc}", self.sep())
            };
            if self.is_absolute(p) {
                // A Windows path rooted without a drive (`\x`) takes the current directory's drive.
                if self.platform == Platform::Win32 && Self::win_root(&acc).2.is_empty() {
                    let device = Self::win_root(&self.cwd).2;
                    acc = format!("{device}{acc}");
                }
                return self.strip_trailing(&self.normalize(&acc));
            }
        }
        let full = if acc.is_empty() {
            self.cwd.clone()
        } else {
            format!("{}{}{acc}", self.cwd, self.sep())
        };
        self.strip_trailing(&self.normalize(&full))
    }

    fn strip_trailing(&self, p: &str) -> String {
        let root_len = match self.platform {
            Platform::Linux => usize::from(p.starts_with('/')),
            Platform::Win32 => Self::win_root(p).0,
        };
        let mut s = p.to_string();
        while s.chars().count() > root_len.max(1)
            && (s.ends_with('/') || (self.platform == Platform::Win32 && s.ends_with('\\')))
        {
            s.pop();
        }
        s
    }

    /// `path.dirname`
    pub fn dirname(&self, path: &str) -> String {
        let c: Vec<char> = path.chars().collect();
        if c.is_empty() {
            return ".".into();
        }
        let root_end = match self.platform {
            Platform::Linux => usize::from(c[0] == '/'),
            Platform::Win32 => Self::win_root(path).0,
        };
        let mut end: Option<usize> = None;
        let mut matched_slash = true;
        let mut i = c.len();
        while i > root_end {
            i -= 1;
            if is_sep(self.platform, c[i]) {
                if !matched_slash {
                    end = Some(i);
                    break;
                }
            } else {
                matched_slash = false;
            }
        }
        match end {
            None => {
                if root_end > 0 {
                    c[..root_end].iter().collect()
                } else {
                    ".".into()
                }
            }
            Some(e) => {
                let e = if e == 0 && root_end > 0 {
                    root_end
                } else {
                    e.max(root_end)
                };
                c[..e].iter().collect()
            }
        }
    }

    /// `path.basename(path)`
    pub fn basename(&self, path: &str) -> String {
        let c: Vec<char> = path.chars().collect();
        let start_min = match self.platform {
            Platform::Win32 if c.len() >= 2 && c[0].is_ascii_alphabetic() && c[1] == ':' => 2,
            _ => 0,
        };
        let mut end = c.len();
        while end > start_min && is_sep(self.platform, c[end - 1]) {
            end -= 1;
        }
        let mut start = end;
        while start > start_min && !is_sep(self.platform, c[start - 1]) {
            start -= 1;
        }
        c[start..end].iter().collect()
    }

    /// `path.extname`
    pub fn extname(&self, path: &str) -> String {
        let base = self.basename(path);
        match base.rfind('.') {
            Some(0) | None => String::new(),
            Some(i) => base[i..].to_string(),
        }
    }

    /// `path.relative(from, to)`
    pub fn relative(&self, from: &str, to: &str) -> String {
        let f = self.resolve(&[from]);
        let t = self.resolve(&[to]);
        let (fc, tc) = if self.platform == Platform::Win32 {
            (f.to_lowercase(), t.to_lowercase())
        } else {
            (f.clone(), t.clone())
        };
        if fc == tc {
            return String::new();
        }
        let sep = self.sep();
        // Only the platform's separators part a path: on POSIX a backslash is part of a name.
        let split = |s: &str| -> Vec<String> {
            s.split(|c| is_sep(self.platform, c))
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        };
        let tp = split(&t);
        let fpc = split(&fc);
        let tpc = split(&tc);
        let mut common = 0;
        while common < fpc.len() && common < tpc.len() && fpc[common] == tpc[common] {
            common += 1;
        }
        let mut out: Vec<String> = vec!["..".into(); fpc.len() - common];
        out.extend(tp[common..].iter().cloned());
        out.join(&sep.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_join_like_node() {
        let p = Paths::new(Platform::Win32, "C:\\work");
        assert_eq!(p.join(&["C:\\a\\b", "c.json"]), "C:\\a\\b\\c.json");
        assert_eq!(p.join(&["C:\\a\\b", "..", "c"]), "C:\\a\\c");
        assert_eq!(p.join(&["a", "./b"]), "a\\b");
        assert_eq!(p.dirname("C:\\a\\b\\c.json"), "C:\\a\\b");
        assert_eq!(p.dirname("C:\\a"), "C:\\");
        assert_eq!(p.basename("C:\\a\\b\\c.json"), "c.json");
        assert_eq!(p.extname("C:\\a\\b\\c.json"), ".json");
        assert_eq!(p.resolve(&["x\\y"]), "C:\\work\\x\\y");
        assert_eq!(p.resolve(&["C:\\a\\", "b"]), "C:\\a\\b");
        assert_eq!(p.resolve(&["\\x"]), "C:\\x");
        assert_eq!(p.relative("C:\\a", "C:\\a\\b\\c"), "b\\c");
        assert_eq!(p.relative("C:\\a", "C:\\d"), "..\\d");
        assert!(p.is_absolute("C:\\a"));
        assert!(!p.is_absolute("a\\b"));
    }

    #[test]
    fn posix_paths_join_like_node() {
        let p = Paths::new(Platform::Linux, "/work");
        assert_eq!(p.join(&["/a/b", "c.json"]), "/a/b/c.json");
        assert_eq!(p.join(&["/a/b/", "../c"]), "/a/c");
        assert_eq!(p.dirname("/a/b/c.json"), "/a/b");
        assert_eq!(p.dirname("/a"), "/");
        assert_eq!(p.basename("/a/b/"), "b");
        assert_eq!(p.resolve(&["x"]), "/work/x");
        assert_eq!(p.relative("/a", "/a/b"), "b");
        assert_eq!(p.extname("/a/.hidden"), "");
        // A backslash is part of a name on POSIX, as in Node's path.posix.relative.
        assert_eq!(p.relative("/r/doom", "/r/doom\\x.png"), "../doom\\x.png");
        assert_eq!(p.relative("/r/doom", "/r/doom/x\\y.png"), "x\\y.png");
    }
}

use crate::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader, Read, Write},
    process::Stdio,
};
use std::{path::Path, process::Command};
use t3_rustgraph::census::{MAX_SOURCE_FILE_BYTES, classify_source_path};
use t3_rustgraph::context::{ChangedRange, DiffChangeKind as Kind};

pub(crate) fn base_files(
    root: &Path,
    base: Option<&str>,
    changes: &[ChangedRange],
) -> Result<BTreeMap<String, String>> {
    let rev = base.unwrap_or("HEAD");
    if !validate_base(rev) {
        return Err("invalid base_ref".into());
    }
    let paths: BTreeSet<_> = changes
        .iter()
        .filter_map(|c| match &c.kind {
            Kind::Added => None,
            Kind::Renamed { from } => Some(from.as_str()),
            _ => Some(c.rel_path.as_str()),
        })
        .filter(|p| {
            !p.contains(['\0', '\r', '\n'])
                && Path::new(p).components().all(|c| {
                    matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                })
                && classify_source_path(p).is_some()
        })
        .collect();
    if paths.is_empty() {
        return Ok(BTreeMap::new());
    }
    let paths: Vec<_> = paths.into_iter().take(64).collect();
    let mut child = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("missing batch stdin")?;
    let output = child.stdout.take().ok_or("missing batch stdout")?;
    // Both pipes can fill even with 64 paths. Close the writer as soon as
    // requests are sent while draining responses independently.
    let (sent, files) = std::thread::scope(|s| {
        let requests = &paths;
        let writer = s.spawn(move || -> io::Result<()> {
            for path in requests {
                writeln!(input, "{rev}:./{path}")?;
            }
            Ok(())
        });
        let files = read_batch(BufReader::new(output), &paths);
        (writer.join(), files)
    });
    if !child.wait()?.success() {
        return Ok(BTreeMap::new());
    }
    sent.map_err(|_| "batch writer failed")??;
    files
}

fn read_batch(mut stream: impl BufRead, paths: &[&str]) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    for &path in paths {
        let mut header = String::new();
        stream.by_ref().take(65537).read_line(&mut header)?;
        let header = header.strip_suffix('\n').ok_or("short batch header")?;
        if header.ends_with(" missing") {
            continue;
        }
        let mut fields = header.split(' ');
        let _oid = fields.next().ok_or("missing object id")?;
        let kind = fields.next().ok_or("missing object type")?;
        let size = fields.next().ok_or("missing object size")?.parse::<u64>()?;
        if fields.next().is_some() {
            return Err("invalid batch header".into());
        }
        let mut payload = stream.by_ref().take(size);
        if kind == "blob" && size <= MAX_SOURCE_FILE_BYTES {
            let mut bytes = Vec::new();
            payload.read_to_end(&mut bytes)?;
            if let Ok(src) = String::from_utf8(bytes) {
                files.insert(path.to_owned(), src);
            }
        } else {
            io::copy(&mut payload, &mut io::sink())?;
        }
        let mut newline = [0];
        if payload.limit() != 0 {
            return Err("short batch payload".into());
        }
        stream.read_exact(&mut newline)?;
        if newline[0] != b'\n' {
            return Err("invalid batch separator".into());
        }
    }
    Ok(files)
}

pub(crate) fn validate_base(base: &str) -> bool {
    !base.is_empty() && !base.starts_with('-') && !base.contains(['\0', '\n', '\r'])
}
pub(crate) fn git(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.args([
        "--no-optional-locks",
        "-c",
        "core.quotePath=false",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-C",
    ])
    .arg(root);
    cmd
}
fn drain(pipe: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(format!(
            "git output exceeds {limit} bytes"
        )));
    }
    Ok(bytes)
}
pub(crate) fn bounded(cmd: &mut Command, limit: u64) -> io::Result<std::process::Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let result = std::thread::scope(|scope| {
        let (send, recv) = std::sync::mpsc::channel();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("git stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("git stderr"))?;
        let sender = send.clone();
        scope.spawn(move || {
            let _ = sender.send((0, drain(stdout, limit)));
        });
        scope.spawn(move || {
            let _ = send.send((1, drain(stderr, 65536)));
        });
        let mut streams = [vec![], vec![]];
        for _ in 0..2 {
            let (idx, result) = recv.recv().map_err(io::Error::other)?;
            match result {
                Ok(bytes) => streams[idx] = bytes,
                Err(e) => {
                    let _ = child.kill();
                    return Err(e);
                }
            }
        }
        Ok(streams)
    });
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let [stdout, stderr] = result?;
    Ok(std::process::Output {
        stdout,
        stderr,
        status,
    })
}
pub(crate) fn missing_parent(root: &Path, base: &str) -> bool {
    if !validate_base(base) {
        return false;
    }
    let resolves = |rev: &str| {
        bounded(
            git(root).args([
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ]),
            65536,
        )
        .map(|o| o.status.success())
        .ok()
    };
    resolves("HEAD") == Some(true)
        && resolves("HEAD^") == Some(false)
        && resolves(base) == Some(false)
}

pub(crate) fn changes(root: &Path, base: Option<&str>) -> Result<Vec<ChangedRange>> {
    if base.is_some_and(|b| !validate_base(b)) {
        return Err("invalid base_ref".into());
    }
    let diff = |revision: &str| {
        bounded(
            git(root).args([
                "diff",
                "--unified=0",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--relative",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "-M",
                revision,
                "--",
            ]),
            16 * 1024 * 1024,
        )
    };
    let mut output = diff(base.unwrap_or("HEAD"))?;
    if base.is_none()
        && !output.status.success()
        && !bounded(git(root).args(["rev-parse", "--verify", "HEAD"]), 65536)?
            .status
            .success()
    {
        let tree = bounded(
            git(root)
                .args(["hash-object", "-t", "tree", "--stdin"])
                .stdin(Stdio::null()),
            65536,
        )?;
        if !tree.status.success() {
            return Err("cannot compute empty Git tree".into());
        }
        output = diff(std::str::from_utf8(&tree.stdout)?.trim())?;
    }

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    parse(output.stdout)
}

fn span(word: &str, sign: char) -> Result<(u32, u32)> {
    let s = word.strip_prefix(sign).ok_or("invalid diff range")?;
    let (start, count) = s.split_once(',').unwrap_or((s, "1"));
    let start = start.parse::<u32>()?;
    let count = count.parse::<u32>()?;
    // Encode a zero-line side as an empty range `(start.max(1), 0)` instead of
    // `(0, 0)`, which `t3-rustgraph` interprets as a whole-file wildcard.
    if count == 0 {
        return Ok((start.max(1), 0));
    }
    Ok((start, start.checked_add(count - 1).ok_or("range overflow")?))
}
fn unquote_git_path(s: &str) -> Result<String> {
    let name = s.trim_end_matches('\t');
    let Some(inner) = name.strip_prefix('"') else {
        return Ok(name.into());
    };
    let mut input = inner.strip_suffix('"').ok_or("unterminated path")?.bytes();
    let mut bytes = Vec::new();
    while let Some(b) = input.next() {
        if b != b'\\' {
            bytes.push(b);
            continue;
        }
        bytes.push(match input.next().ok_or("missing escape")? {
            c @ (b'\\' | b'"') => c,
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'v' => 11,
            first @ b'0'..=b'3' => {
                let mut octal = first - b'0';
                for _ in 0..2 {
                    let digit = input
                        .next()
                        .filter(|c| matches!(c, b'0'..=b'7'))
                        .ok_or("invalid octal escape")?;
                    octal = octal * 8 + (digit - b'0');
                }
                octal
            }
            _ => return Err("invalid Git path escape".into()),
        });
    }
    Ok(String::from_utf8(bytes)?)
}
fn destination(header: &str) -> Result<String> {
    if let Some(first) = header.strip_prefix('"') {
        let mut chars = first.char_indices();
        while let Some((i, c)) = chars.next() {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                unquote_git_path(&header[..i + 2])?;
                let second = first[i + 1..]
                    .strip_prefix(' ')
                    .ok_or("missing destination")?;
                let path = unquote_git_path(second)?;
                return Ok(path.strip_prefix("b/").ok_or("invalid destination")?.into());
            }
        }
        return Err("unterminated path".into());
    }
    if let Some((_, quoted)) = header.split_once(" \"b/") {
        return unquote_git_path(&format!("\"{quoted}"));
    }
    if let Some(pair) = header.strip_prefix("a/")
        && pair.len() >= 3
        && (pair.len() - 3).is_multiple_of(2)
        && let Some((left, right)) = pair.split_at_checked((pair.len() - 3) / 2)
        && right.strip_prefix(" b/") == Some(left)
    {
        return Ok(left.into());
    }
    Ok(header
        .split_once(" b/")
        .ok_or("invalid diff header")?
        .1
        .into())
}
fn parse(diff: impl AsRef<[u8]>) -> Result<Vec<ChangedRange>> {
    let mut out = vec![];
    let mut current: Option<ChangedRange> = None;
    let mut hunks = false;
    let mut mode = false;
    let mut binary = false;
    for bytes in diff
        .as_ref()
        .split(|b| *b == b'\n')
        .chain([b"diff --git ".as_slice()])
    {
        if hunks && !bytes.starts_with(b"diff --git ") && !bytes.starts_with(b"@@ ") {
            continue;
        }
        let header = if bytes.starts_with(b"@@ ") {
            bytes
                .windows(3)
                .position(|s| s == b" @@")
                .map_or(bytes, |i| &bytes[..i])
        } else {
            bytes
        };
        let line = std::str::from_utf8(header)?;
        if let Some(header) = line.strip_prefix("diff --git ") {
            if let Some(range) = current.take()
                && !hunks
                && (!mode || binary || !matches!(range.kind, Kind::Modified))
            {
                out.push(range);
            }
            mode = false;
            binary = false;
            hunks = false;
            if header.is_empty() {
                continue;
            }
            let rel_path = destination(header)?;
            current = Some(ChangedRange {
                rel_path,
                kind: Kind::Modified,
                old_line_start: 0,
                old_line_end: 0,
                new_line_start: 0,
                new_line_end: 0,
            });
            continue;
        }
        let Some(r) = current.as_mut() else { continue };
        if let Some(h) = line.strip_prefix("@@ ") {
            let mut fields = h.split_whitespace();
            (r.old_line_start, r.old_line_end) =
                span(fields.next().ok_or("missing old span")?, '-')?;
            (r.new_line_start, r.new_line_end) =
                span(fields.next().ok_or("missing new span")?, '+')?;
            out.push(r.clone());
            hunks = true;
        } else if !hunks {
            mode |= line.starts_with("old mode ") || line.starts_with("new mode ");
            binary |= line.starts_with("Binary files ") || line == "GIT binary patch";
            if line.starts_with("new file mode ") {
                r.kind = Kind::Added;
                r.old_line_start = 1;
                r.old_line_end = 0;
            } else if line.starts_with("deleted file mode ") {
                r.kind = Kind::Deleted;
                r.new_line_start = 1;
                r.new_line_end = 0;
            } else if let Some(from) = line.strip_prefix("rename from ") {
                r.kind = Kind::Renamed {
                    from: unquote_git_path(from)?,
                };
            } else if let Some(to) = line.strip_prefix("rename to ") {
                r.rel_path = unquote_git_path(to)?;
            } else if let Some(p) = line.strip_prefix("+++ ")
                && let Some(name) = unquote_git_path(p)?.strip_prefix("b/")
            {
                r.rel_path = name.into();
            } else if let Some(p) = line.strip_prefix("--- ")
                && let Some(name) = unquote_git_path(p)?.strip_prefix("a/")
                && matches!(r.kind, Kind::Deleted)
            {
                r.rel_path = name.into();
            }
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_hunk_preserves_destination() -> Result<()> {
        for marker in ["+++ b/new.rs", "+++ /dev/null"] {
            let diff = format!(
                "diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n{marker}\n@@ -2 +3 @@"
            );
            let ranges = parse(&diff)?;
            assert_eq!(ranges.len(), 1);
            assert_eq!(ranges[0].rel_path, "new.rs");
            assert_eq!(
                ranges[0].kind,
                Kind::Renamed {
                    from: "old.rs".into()
                }
            );
        }
        Ok(())
    }
    #[test]
    fn ranges() -> Result<()> {
        let v = parse(
            "diff --git a/a b/a
new file mode 100644
@@ -0,0 +1,2 @@
diff --git a/b b/b
@@ -1 +1 @@
@@ -7,2 +7,0 @@
@@ -5,0 +6,2 @@
diff --git a/c b/c
deleted file mode 100644
@@ -1 +0,0 @@
diff --git a/d b/e
rename from d
rename to e",
        )?;
        assert_eq!(v.len(), 6);
        assert_eq!(v[0].kind, Kind::Added);
        assert_eq!(
            (
                v[0].old_line_start,
                v[0].old_line_end,
                v[0].new_line_start,
                v[0].new_line_end
            ),
            (1, 0, 1, 2)
        );
        assert_eq!(v[1].kind, Kind::Modified);
        assert_eq!(
            (
                v[2].old_line_start,
                v[2].old_line_end,
                v[2].new_line_start,
                v[2].new_line_end
            ),
            (7, 8, 7, 0)
        );
        assert_eq!(
            (
                v[3].old_line_start,
                v[3].old_line_end,
                v[3].new_line_start,
                v[3].new_line_end
            ),
            (5, 0, 6, 7)
        );
        assert_eq!(v[4].kind, Kind::Deleted);
        assert_eq!(
            (
                v[4].old_line_start,
                v[4].old_line_end,
                v[4].new_line_start,
                v[4].new_line_end
            ),
            (1, 1, 1, 0)
        );
        assert_eq!(v[5].kind, Kind::Renamed { from: "d".into() });
        assert_eq!(v[5].rel_path, "e");
        assert_eq!(
            (
                v[5].old_line_start,
                v[5].old_line_end,
                v[5].new_line_start,
                v[5].new_line_end
            ),
            (0, 0, 0, 0)
        );
        assert!(changes(Path::new("."), Some("--output=x")).is_err());
        Ok(())
    }
}

#[test]
fn symmetric_mode_change() -> Result<()> {
    assert_eq!(
        parse("diff --git a/dir b/run.sh b/dir b/run.sh\nold mode 100644\nnew mode 100755\n@@ -1 +1 @@")?[0]
            .rel_path,
        "dir b/run.sh"
    );
    Ok(())
}
#[test]
fn quoted_bytes() -> Result<()> {
    assert_eq!(
        parse(r#"diff --git "a/caf\303\251\v\a.rs" "b/caf\303\251\v\a.rs""#)?[0].rel_path,
        "café\u{b}\u{7}.rs"
    );
    Ok(())
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use std::{fs, path::PathBuf};
    struct Repo(PathBuf);
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn change(path: &str) -> ChangedRange {
        ChangedRange {
            rel_path: path.into(),
            kind: Kind::Modified,
            old_line_start: 0,
            old_line_end: 0,
            new_line_start: 0,
            new_line_end: 0,
        }
    }
    #[test]
    fn batch_paths_and_alignment() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("rg-batch-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let repo = Repo(dir);
        let root = &repo.0;
        let sub = root.join("dir space");
        fs::create_dir(&sub)?;
        let changes = ["a.rs", "b.rs", "c.rs", "d.rs", "z.rs"].map(change);
        assert!(base_files(root, None, &changes)?.is_empty());
        assert!(git(root).args(["init", "-q"]).status()?.success());
        assert!(base_files(root, None, &changes)?.is_empty());
        assert!(base_files(root, Some("--help"), &[]).is_err());
        fs::write(sub.join("b.rs"), [0xff, 10])?;
        fs::write(
            sub.join("c.rs"),
            vec![0; MAX_SOURCE_FILE_BYTES as usize + 1],
        )?;
        fs::create_dir(sub.join("d.rs"))?;
        fs::write(sub.join("d.rs/inner.rs"), "")?;
        fs::write(sub.join("z.rs"), "one\ntwo\0three")?;
        let mut many = Vec::new();
        for i in (0..70).rev() {
            let name = format!("file{i:02}.rs");
            fs::write(root.join(&name), &name)?;
            many.push(change(&name));
        }
        assert!(git(root).args(["add", "."]).status()?.success());
        let tree = git(root).arg("write-tree").output()?;
        assert!(tree.status.success());
        let tree = std::str::from_utf8(&tree.stdout)?.trim();
        let files = base_files(&sub, Some(tree), &changes)?;
        assert_eq!(
            files,
            BTreeMap::from([("z.rs".into(), "one\ntwo\0three".into())])
        );
        let mut rename = change("new.rs");
        rename.kind = Kind::Renamed {
            from: "dir space/z.rs".into(),
        };
        assert_eq!(
            base_files(root, Some(tree), &[rename])?["dir space/z.rs"],
            files["z.rs"]
        );
        let files = base_files(root, Some(tree), &many)?;
        assert_eq!(files.len(), 64);
        assert!(files.contains_key("file63.rs") && !files.contains_key("file64.rs"));
        assert!(read_batch(&b"id blob 3\nab"[..], &["a.rs"]).is_err());
        assert!(read_batch(&b"id blob 1\na!"[..], &["a.rs"]).is_err());
        Ok(())
    }
}

#[test]
fn r22_metadata_only() -> Result<()> {
    assert!(parse("diff --git a/a b/a\nold mode 100644\nnew mode 100755")?.is_empty());
    for header in [
        "Binary files a/a and b/a differ",
        "GIT binary patch",
        "deleted file mode 100644",
        "new file mode 100644",
    ] {
        let r = &parse(format!("diff --git a/a b/a\n{header}"))?[0];
        assert_eq!((r.old_line_end, r.new_line_end), (0, 0));
    }
    Ok(())
}
#[test]
fn r22_git_bounds_and_encoding() -> Result<()> {
    let root = Path::new(".");
    assert!(bounded(git(root).arg("--version"), 2).is_err());
    assert!(parse(b"diff --git a/a b/\xff\n").is_err());
    assert_eq!(
        parse(b"diff --git a/a b/a\n@@ -1 +1 @@ \xff\n-\xff\n+\xff\n")?.len(),
        1
    );
    Ok(())
}

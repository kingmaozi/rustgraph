use crate::Result;
use std::{path::Path, process::Command};
use t3_rustgraph::context::{ChangedRange, DiffChangeKind as Kind};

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
pub(crate) fn changes(root: &Path, base: Option<&str>) -> Result<Vec<ChangedRange>> {
    if base.is_some_and(|b| !validate_base(b)) {
        return Err("invalid base_ref".into());
    }
    let diff = |revision: &str| {
        git(root)
            .args([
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
            ])
            .output()
    };
    let mut output = diff(base.unwrap_or("HEAD"))?;
    if base.is_none()
        && !output.status.success()
        && !git(root)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()?
            .status
            .success()
    {
        let tree = git(root)
            .args(["hash-object", "-t", "tree", "--stdin"])
            .stdin(std::process::Stdio::null())
            .output()?;
        if !tree.status.success() {
            return Err("cannot compute empty Git tree".into());
        }
        output = diff(std::str::from_utf8(&tree.stdout)?.trim())?;
    }

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    parse(&String::from_utf8_lossy(&output.stdout))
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
fn parse(diff: &str) -> Result<Vec<ChangedRange>> {
    let mut out = vec![];
    let mut current = None;
    let mut hunks = false;
    for line in diff.lines().chain(["diff --git "]) {
        if let Some(header) = line.strip_prefix("diff --git ") {
            if let Some(range) = current.take()
                && !hunks
            {
                out.push(range)
            }
            hunks = false;
            if header.is_empty() {
                continue;
            }
            let rel_path = destination(header)?;
            // Mode changes and pure renames have no hunk. Anchor them at line one.
            current = Some(ChangedRange {
                rel_path,
                kind: Kind::Modified,
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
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
            } else if matches!(r.kind, Kind::Deleted)
                && let Some(p) = line.strip_prefix("--- ")
                && let Some(name) = unquote_git_path(p)?.strip_prefix("a/")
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
        assert!(changes(Path::new("."), Some("--output=x")).is_err());
        Ok(())
    }
}

#[test]
fn symmetric_mode_change() -> Result<()> {
    assert_eq!(
        parse("diff --git a/dir b/run.sh b/dir b/run.sh\nold mode 100644\nnew mode 100755")?[0]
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

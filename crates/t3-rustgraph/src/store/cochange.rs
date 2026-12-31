//! Bounded Git history, computed after structural sync releases its SQLite transaction.
use super::*;
use crate::census::is_ignored_rel_path;
use std::{cmp::Reverse, io::Read, process::Stdio, rc::Rc, sync::mpsc, thread, time::Duration};

const COCHANGE_VERSION: &str = "2";
const MAX_COCHANGE_COMMITS: usize = 300;
const MAX_FILES_PER_COMMIT: usize = 150;
const MIN_COCHANGE_COMMITS: u32 = 3;
const MIN_COCHANGE_JACCARD: f64 = 0.25;
const MAX_PEERS_PER_FILE: usize = 16;
const MAX_COCHANGE_ROWS: usize = 50_000;
const MAX_GIT_LOG_BYTES: usize = 4 * 1024 * 1024;
const GIT_LOG_TIMEOUT_MS: u64 = 3000;

fn shallow_sig(root: &Path) -> String {
    let Some(parent) = root.ancestors().find(|d| d.join(".git").exists()) else {
        return "absent".into();
    };
    let mut git = parent.join(".git");
    if git.is_file()
        && let Ok(pointer) = fs::read_to_string(&git)
        && let Some(dir) = pointer.strip_prefix("gitdir: ")
    {
        git = parent.join(dir.trim_end());
    }
    if let Ok(dir) = fs::read_to_string(git.join("commondir")) {
        git = git.join(dir.trim_end());
    }
    let Ok(meta) = fs::metadata(git.join("shallow")) else {
        return "absent".into();
    };
    let ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("exists:{}:{ns}", meta.len())
}

fn git(root: &Path, args: &[&str], deadline: Instant) -> Option<Vec<u8>> {
    let mut child = crate::census::git_command()
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let result = (|| {
        let stdout = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .spawn(move || {
                let mut bytes = Vec::new();
                let read = stdout
                    .take((MAX_GIT_LOG_BYTES + 1) as u64)
                    .read_to_end(&mut bytes);
                let _ = tx.send(read.map(|_| bytes));
            })
            .ok()?;
        let bytes = rx
            .recv_timeout(deadline.checked_duration_since(Instant::now())?)
            .ok()?
            .ok()?;
        if bytes.len() > MAX_GIT_LOG_BYTES {
            return None;
        }
        // EOF alone does not guarantee the child exited.
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().ok()? {
                return status.success().then_some(bytes);
            }
            thread::sleep(Duration::from_millis(1));
        }
        None
    })();
    if result.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn commits<'a>(bytes: &'a [u8], mut visit: impl FnMut(&[&'a [u8]])) {
    let mut files = Vec::new();
    let mut first = false;
    let mut seen_header = false;
    for token in bytes.split(|&b| b == 0) {
        if matches!(token.len(), 41 | 65)
            && token[0] == 0x1e
            && token[1..].iter().all(u8::is_ascii_hexdigit)
        {
            visit(&files);
            files.clear();
            first = true;
            seen_header = true;
        } else if seen_header && files.len() <= MAX_FILES_PER_COMMIT {
            let name = if first {
                first = false;
                token.strip_prefix(b"\n").unwrap_or(token)
            } else {
                token
            };
            if !name.is_empty() && !files.contains(&name) {
                files.push(name);
            }
        }
    }
    visit(&files);
}

struct Pair {
    a: Rc<str>,
    b: Rc<str>,
    count: u32,
    weight_x10000: u16,
    live_endpoints: u8,
}
pub(crate) fn quantize(weight: f64) -> u16 {
    (weight * 10_000.0).round().clamp(0.0, 10_000.0) as u16
}
pub(crate) fn weight(value: u16) -> f64 {
    f64::from(value) / 10_000.0
}

fn compute(root: &Path, live_files: &HashSet<String>) -> Option<Vec<Pair>> {
    let deadline = Instant::now() + Duration::from_millis(GIT_LOG_TIMEOUT_MS);
    let prefix = if root.join(".git").exists() {
        String::new()
    } else {
        let s = String::from_utf8(git(root, &["rev-parse", "--show-prefix"], deadline)?).ok()?;
        s.strip_suffix('\n')?.to_owned()
    };
    let mut bytes = git(
        root,
        &[
            "log",
            "--no-show-signature",
            "--no-merges",
            "--no-renames",
            "-z",
            "--name-only",
            "--format=tformat:%x1e%H",
            "-n",
            &MAX_COCHANGE_COMMITS.to_string(),
            "--",
            ".",
        ],
        deadline,
    )?;
    let guard = SafePathGuard::open_existing_dir_no_follow(root).ok()?;
    // Normalize in place so paths and cache keys can borrow the log buffer.
    for byte in &mut bytes {
        if *byte == b'\\' {
            *byte = b'/';
        }
    }
    let mut cache = HashMap::new();
    let mut singles = HashMap::new();
    let mut singles_w = HashMap::<_, f64>::new();
    let mut pairs = HashMap::<_, u32>::new();
    let mut pairs_w = HashMap::<_, f64>::new();
    commits(&bytes, |raw| {
        if raw.is_empty() || raw.len() > MAX_FILES_PER_COMMIT {
            return;
        }
        let commit_w = 1.0 / (raw.len() as f64);
        let mut files = Vec::new();
        for name in raw {
            let Ok(name) = std::str::from_utf8(name) else {
                continue;
            };
            let Some(rel) = name.strip_prefix(&prefix) else {
                continue;
            };
            let p = rel.strip_prefix("./").unwrap_or(rel);
            if !is_ignored_rel_path(p)
                && (live_files.contains(p)
                    || *cache
                        .entry(p)
                        .or_insert_with(|| guard.verify_regular_nofollow(p).is_ok()))
            {
                files.push(p);
            }
        }
        files.sort_unstable();
        files.dedup();
        for (i, &a) in files.iter().enumerate() {
            *singles.entry(a).or_insert(0u32) += 1;
            *singles_w.entry(a).or_insert(0.0) += commit_w;
            for &b in &files[i + 1..] {
                *pairs.entry((a, b)).or_default() += 1;
                *pairs_w.entry((a, b)).or_insert(0.0) += commit_w;
            }
        }
    });
    // Share long paths across retained pairs after the log buffer is dropped.
    let mut paths = HashMap::<&str, Rc<str>>::new();
    let mut rows: Vec<_> = pairs
        .into_iter()
        .filter_map(|((a, b), count)| {
            if count < MIN_COCHANGE_COMMITS {
                return None;
            }
            let raw_jaccard = f64::from(count) / f64::from(singles[&a] + singles[&b] - count);
            let pw = pairs_w[&(a, b)];
            let decayed_jaccard = pw / (singles_w[&a] + singles_w[&b] - pw).max(f64::EPSILON);
            let decayed_bonus = (2.0 * pw / f64::from(count)).min(1.0);
            let w = (0.7 * raw_jaccard + 0.3 * decayed_jaccard) * (0.7 + 0.3 * decayed_bonus);
            let keep = w >= MIN_COCHANGE_JACCARD
                || (count >= 5 && raw_jaccard >= 0.20 && pw >= 0.05 && w >= 0.15);
            keep.then(|| Pair {
                a: paths.entry(a).or_insert_with(|| a.into()).clone(),
                b: paths.entry(b).or_insert_with(|| b.into()).clone(),
                count,
                weight_x10000: quantize(w),
                live_endpoints: u8::from(live_files.contains(a)) + u8::from(live_files.contains(b)),
            })
        })
        .collect();
    rows.sort_unstable_by(|a, b| {
        let score = |p: &Pair| {
            (
                Reverse(p.weight_x10000),
                Reverse(p.count),
                Reverse(p.live_endpoints),
            )
        };
        score(a)
            .cmp(&score(b))
            .then_with(|| (&a.a, &a.b).cmp(&(&b.a, &b.b)))
    });
    let mut ranks = HashMap::new();
    rows.retain(|p| {
        let mut top = false;
        for f in [&p.a, &p.b] {
            let n = ranks.entry(f.clone()).or_insert(0);
            *n += 1;
            top |= *n <= MAX_PEERS_PER_FILE;
        }
        top
    });
    rows.truncate(MAX_COCHANGE_ROWS);
    Some(rows)
}

pub(super) fn refresh(conn: &mut Connection, root: &Path, wt: &str, head: &str) -> T3Result<()> {
    let input = if head.is_empty() {
        "none".into()
    } else {
        format!("v{COCHANGE_VERSION}:{head}:shallow={}", shallow_sig(root))
    };
    let [v, i, c] =
        ["cochange_version", "cochange_input", "cochange_complete"].map(|k| scope_key(k, wt));
    // A failed attempt is also cached until the history boundary changes.
    if version_matches(conn, &v, COCHANGE_VERSION)?
        && version_matches(conn, &i, &input)?
        && matches!(meta_or(conn, &c, "")?.as_str(), "0" | "1")
    {
        return Ok(());
    }
    let rows = if head.is_empty() {
        Some(vec![])
    } else {
        // A truncated scan may retain stale rows. Only trust complete scopes.
        let mut live_files = HashSet::new();
        if version_matches(conn, &scope_key("extractor_version", wt), EXTRACTOR_VERSION)? {
            let sql = format!(
                "SELECT rel_path FROM cg_files WHERE {}",
                VisibleScope::for_conn(conn, wt)?.file_visible("cg_files", 1, true)
            );
            live_files = conn
                .prepare(&sql)
                .map_err(sqlite_err)?
                .query_map([wt], |r| r.get::<_, String>(0))
                .map_err(sqlite_err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sqlite_err)?;
        }
        compute(root, &live_files)
    };
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sqlite_err)?;
    tx.execute("DELETE FROM cg_cochange WHERE worktree_id=?1", [wt])
        .map_err(sqlite_err)?;
    if let Some(rows) = &rows {
        let now = now_epoch_ms();
        let mut insert = tx
            .prepare(
                "INSERT INTO cg_cochange(worktree_id,file_a,file_b,co_commits,weight,updated_at_ms)
             VALUES(?1,?2,?3,?4,?5,?6)",
            )
            .map_err(sqlite_err)?;
        for p in rows {
            insert
                .execute(params![
                    wt,
                    &*p.a,
                    &*p.b,
                    p.count,
                    weight(p.weight_x10000),
                    now
                ])
                .map_err(sqlite_err)?;
        }
    }
    set_meta(&tx, &v, COCHANGE_VERSION)?;
    set_meta(&tx, &i, &input)?;
    set_meta(&tx, &c, if rows.is_some() { "1" } else { "0" })?;
    tx.commit().map_err(sqlite_err)
}

pub(crate) fn scan(
    g: &RustGraph,
    path: Option<&str>,
    mut visit: impl FnMut(&str, &str, u32, u16) -> bool,
) -> T3Result<bool> {
    let conn = &g.conn;
    if !has_table(conn, "cg_cochange")? || !has_table(conn, "cg_meta")? {
        return Ok(true);
    }
    let scope_id = g.storage_wt();
    let mut wt = scope_id.as_str();
    if !wt.is_empty()
        && !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key=?1)",
                [scope_key("cochange_version", wt)],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sqlite_err)?
    {
        wt = "";
    }
    if !matches!(
        meta_or(conn, &scope_key("cochange_version", wt), "")?.as_str(),
        "1" | COCHANGE_VERSION
    ) || !version_matches(conn, &scope_key("cochange_complete", wt), "1")?
    {
        return Ok(true);
    }
    let sql = if path.is_some() {
        "SELECT file_a,file_b,co_commits,weight FROM cg_cochange WHERE worktree_id=?1 AND file_a=?2
         UNION ALL
         SELECT file_a,file_b,co_commits,weight FROM cg_cochange WHERE worktree_id=?1 AND file_b=?2"
    } else {
        "SELECT file_a,file_b,co_commits,weight FROM cg_cochange WHERE worktree_id=?1"
    };
    let mut stmt = conn.prepare_cached(sql).map_err(sqlite_err)?;
    let mut rows = if let Some(p) = path {
        stmt.query([wt, p])
    } else {
        stmt.query([wt])
    }
    .map_err(sqlite_err)?;
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        if !visit(
            text_field(r, 0)?,
            text_field(r, 1)?,
            r.get(2).map_err(sqlite_err)?,
            quantize(r.get(3).map_err(sqlite_err)?),
        ) {
            return Ok(false);
        }
    }
    Ok(true)
}

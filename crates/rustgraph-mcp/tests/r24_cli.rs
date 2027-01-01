use std::{fs, process::Command};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(std::path::PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Repo {
    fn new(label: &str) -> Result<Self> {
        let r = Self(std::env::temp_dir().join(format!("graph24-{label}-{}", std::process::id())));
        fs::create_dir_all(r.0.join("repo/billing"))?;
        let mut src = format!(
            "/// 结账核验\npub fn applyRate() {{\n{}    finish();\n}}\n",
            "    check();\n".repeat(56)
        );
        src.push_str(
            "pub fn run(){applyRate();}\npub fn tax(){}\npub fn fee(){}\npub fn charge(){}\n",
        );
        src.push_str(&format!(
            "pub fn large() {{\n{}    finish();\n}}\n",
            "    check();\n".repeat(150)
        ));
        fs::write(r.0.join("repo/billing/rate.rs"), src)?;
        r.cli(&["index"])?;
        Ok(r)
    }
    fn cli(&self, args: &[&str]) -> Result<String> {
        let out = Command::new(env!("CARGO_BIN_EXE_rustgraph"))
            .arg("--root")
            .arg(self.0.join("repo"))
            .arg("--data-dir")
            .arg(self.0.join("data"))
            .args(args)
            .output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    }
}
#[test]
fn point_and_explicit_range() -> Result {
    let r = Repo::new("point")?;
    let text = r.cli(&[
        "read-evidence",
        "billing/rate.rs:42",
        "billing/rate.rs:L42-L42",
        "billing/rate.rs:120",
    ])?;
    assert!(
        text.contains(":L2-L60") && text.contains(":L42-L42") && text.contains(":L90-L150"),
        "{text}"
    );
    Ok(())
}
#[test]
fn full_body_search() -> Result {
    let r = Repo::new("body")?;
    let text = r.cli(&["search", "applyRate", "--with-body"])?;
    assert!(
        text.contains("billing/rate.rs:L2-L60") && text.contains("finish();"),
        "{text}"
    );
    let text = r.cli(&["search", "applyRate"])?;
    assert!(text.contains("billing/rate.rs:L2-L60") && !text.contains("finish();"));
    Ok(())
}
#[test]
fn four_and_caller() -> Result {
    let r = Repo::new("four")?;
    let text = r.cli(&[
        "context-pack",
        "--symbol",
        "applyRate",
        "--symbol",
        "tax",
        "--symbol",
        "fee",
        "--symbol",
        "charge",
    ])?;
    for s in [
        "finish();",
        "fn tax(){}",
        "fn fee(){}",
        "fn charge(){}",
        "fn run(){applyRate();}",
    ] {
        assert!(text.contains(s), "{s}: {text}");
    }
    assert!(text.len() <= 10240);
    let big = r.cli(&["context-pack", "--query", "large"])?;
    assert!(
        big.contains("[L65..L217]")
            && big.contains("fn large")
            && big.matches("check();").count() < 100,
        "{big}"
    );
    Ok(())
}
#[test]
fn mixed_query() -> Result {
    let r = Repo::new("mixed")?;
    for q in ["billing/ apply_rate 业务", "结账核验"] {
        for mut args in [vec!["search"], vec!["context-pack", "--query"]] {
            args.push(q);
            let text = r.cli(&args)?;
            assert!(text.contains("applyRate"), "{q} {text}");
        }
    }
    Ok(())
}

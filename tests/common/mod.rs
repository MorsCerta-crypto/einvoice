use std::{collections::BTreeSet, fs, path::{Path, PathBuf}, process::Command};

#[derive(Debug)]
pub struct KositResult { pub acceptable: bool, pub schema_ok: bool, pub codes: BTreeSet<String>, pub xsd_err: String }

fn has_local_java() -> bool { Command::new("java").arg("-version").output().is_ok_and(|o| o.status.success()) }

fn has_docker_oracle() -> bool { Command::new("docker").args(["image", "inspect", "einvoice-oracle"]).output().is_ok_and(|o| o.status.success()) }

/// Builds a `Command` targeting either local Java/veraPDF or the `einvoice-oracle` Docker image.
pub fn oracle_cmd(program: &str) -> Option<Command> {
    if matches!(program, "java" | "sh") && has_local_java() { return Some(Command::new(program)); }
    if program == "verapdf" && Command::new("verapdf").arg("--version").output().is_ok_and(|o| o.status.success()) { return Some(Command::new("verapdf")); }
    if has_docker_oracle() {
        let cwd = std::env::current_dir().expect("cwd");
        let mut cmd = Command::new("docker");
        cmd.args(["run", "--rm", "-v"]).arg(format!("{}:/work", cwd.display())).args(["-w", "/work", "einvoice-oracle", program]);
        return Some(cmd);
    }
    None
}

pub fn eval_tmp_dir(tag: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = PathBuf::from(format!("target/eval-tmp/{tag}_{}_{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create eval tmp dir");
    dir
}

/// Runs KoSIT Validator v1.6.3 in a single batch JVM call and parses exact `<rep:message code="...">` IDs.
pub fn run_kosit_batch(scenarios: &str, repo_dir: &str, files: &[(&str, PathBuf)]) -> Option<Vec<(String, KositResult)>> {
    if !Path::new("eval/oracle/validator.jar").exists() || !Path::new(scenarios).exists() { return None; }
    let mut cmd = oracle_cmd("java")?;
    let out_dir = eval_tmp_dir("kosit_batch");
    let in_dir = out_dir.join("in");
    fs::create_dir_all(&in_dir).expect("create kosit input dir");

    cmd.args(["-jar", "eval/oracle/validator.jar", "-s", scenarios, "-r", repo_dir, "-o"]).arg(&out_dir);
    for (idx, (_, p)) in files.iter().enumerate() {
        let staged = in_dir.join(format!("doc_{idx:04}.xml"));
        fs::copy(p, &staged).unwrap_or_else(|e| panic!("stage {}: {e}", p.display()));
        cmd.arg(&staged);
    }
    let output = cmd.output().expect("invoke KoSIT validator");
    if !output.status.success() && fs::read_dir(&out_dir).map_or(true, |mut d| d.next().is_none()) {
        panic!("KoSIT validator failed: {}", String::from_utf8_lossy(&output.stderr));
    }

    let mut results = Vec::with_capacity(files.len());
    for (idx, (label, _)) in files.iter().enumerate() {
        let rep_path = out_dir.join(format!("doc_{idx:04}-report.xml"));
        let rep_xml = fs::read_to_string(&rep_path).unwrap_or_else(|e| panic!("missing KoSIT report {}: {e}", rep_path.display()));
        let doc = roxmltree::Document::parse(&rep_xml).expect("parse KoSIT report XML");
        let acceptable = doc.descendants().any(|n| n.is_element() && n.tag_name().name() == "accept");
        let schema_ok = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "validationStepResult" && n.attribute("id") == Some("val-xsd"))
            .and_then(|n| n.attribute("valid")).map_or(true, |v| v == "true");
        let codes: BTreeSet<String> =
            doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "message").filter_map(|n| n.attribute("code").map(str::to_string)).collect();
        let xsd_err = doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "message" && n.attribute("code").is_some_and(|c| c.starts_with("cvc-")))
            .filter_map(|n| n.text().map(|t| t.trim().to_string())).collect::<Vec<_>>().join(" | ");
        results.push(((*label).to_string(), KositResult { acceptable, schema_ok, codes, xsd_err }));
    }
    let _ = fs::remove_dir_all(&out_dir);
    Some(results)
}

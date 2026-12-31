use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::Context;

use super::doc::DocKind;
#[cfg(unix)]
use super::process::is_executable_file;
#[cfg(windows)]
use super::process::no_window;
use super::process::{find_cli_binary, run_command_with_timeout};
use super::{
    atomic_copy_regular_file_bounded, copy_regular_file_bounded, validate_regular_file_size,
    MAX_EXTRACT_FILE_BYTES,
};
use crate::services::files;

pub(super) struct ConvertedDocx {
    _temp_dir: tempfile::TempDir,
    pub(super) path: PathBuf,
}

pub(super) struct ConvertedDocxBatch {
    _temp_dir: Option<tempfile::TempDir>,
    pub(super) paths: Vec<Option<PathBuf>>,
}

pub(super) fn convert_doc_to_docx(path: &Path, kind: DocKind) -> anyhow::Result<ConvertedDocx> {
    let temp_dir = tempfile::tempdir().context("create temp dir for doc conversion")?;
    let mut batch = convert_staged_batch(temp_dir, &[(path, kind)]);
    let converted = batch
        .paths
        .pop()
        .flatten()
        .filter(|p| is_nonempty_file(p))
        .with_context(|| format!("Failed to convert {:?} to docx", path))?;

    Ok(ConvertedDocx {
        _temp_dir: batch
            ._temp_dir
            .context("missing temp dir for doc conversion")?,
        path: converted,
    })
}

pub(super) fn convert_docs_batch_to_docx(inputs: &[(&Path, DocKind)]) -> ConvertedDocxBatch {
    let Ok(temp_dir) = tempfile::tempdir() else {
        return ConvertedDocxBatch {
            _temp_dir: None,
            paths: vec![None; inputs.len()],
        };
    };
    convert_staged_batch(temp_dir, inputs)
}

fn convert_staged_batch(
    temp_dir: tempfile::TempDir,
    inputs: &[(&Path, DocKind)],
) -> ConvertedDocxBatch {
    if inputs.is_empty() {
        return ConvertedDocxBatch {
            _temp_dir: Some(temp_dir),
            paths: Vec::new(),
        };
    }

    let in_dir = temp_dir.path().join("in");
    let out_dir = temp_dir.path().join("out");
    if fs::create_dir_all(&in_dir).is_err() || fs::create_dir_all(&out_dir).is_err() {
        return ConvertedDocxBatch {
            _temp_dir: Some(temp_dir),
            paths: vec![None; inputs.len()],
        };
    }

    struct StagedItem {
        idx: usize,
        in_path: PathBuf,
        out_path: PathBuf,
    }

    let mut staged: Vec<StagedItem> = Vec::with_capacity(inputs.len());
    for (idx, &(src_path, kind)) in inputs.iter().enumerate() {
        let ext = match kind {
            DocKind::Rtf => "rtf",
            _ => "doc",
        };
        let in_path = in_dir.join(format!("doc_{idx}.{ext}"));
        let out_path = out_dir.join(format!("doc_{idx}.docx"));
        if copy_regular_file_bounded(src_path, &in_path, MAX_EXTRACT_FILE_BYTES).is_ok() {
            staged.push(StagedItem {
                idx,
                in_path,
                out_path,
            });
        }
    }

    let mut results: Vec<Option<PathBuf>> = vec![None; inputs.len()];
    if staged.is_empty() {
        return ConvertedDocxBatch {
            _temp_dir: Some(temp_dir),
            paths: results,
        };
    }

    if let Some(soffice) = find_soffice_binary() {
        let profile_dir = temp_dir.path().join("lo_profile");
        if fs::create_dir_all(&profile_dir).is_ok()
            && write_hardened_lo_profile(&profile_dir).is_ok()
        {
            let staged_inputs: Vec<&Path> = staged.iter().map(|s| s.in_path.as_path()).collect();
            if let Err(err) = run_soffice_convert(&soffice, &profile_dir, &out_dir, &staged_inputs)
            {
                tracing::warn!(error = %err, "LibreOffice conversion failed");
            }
            for item in &staged {
                if is_nonempty_file(&item.out_path) {
                    results[item.idx] = Some(item.out_path.clone());
                }
            }
        }
    }

    #[cfg(windows)]
    {
        let remaining: Vec<(&Path, &Path, usize)> = staged
            .iter()
            .filter(|item| results[item.idx].is_none())
            .map(|item| (item.in_path.as_path(), item.out_path.as_path(), item.idx))
            .collect();

        if !remaining.is_empty() {
            let pairs: Vec<(&Path, &Path)> = remaining
                .iter()
                .map(|&(in_p, out_p, _)| (in_p, out_p))
                .collect();
            run_word_com_convert(&pairs, temp_dir.path());
            for &(_, out_p, idx) in &remaining {
                if is_nonempty_file(out_p) {
                    results[idx] = Some(out_p.to_path_buf());
                }
            }
        }
    }

    ConvertedDocxBatch {
        _temp_dir: Some(temp_dir),
        paths: results,
    }
}

fn is_nonempty_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file() && m.len() > 0 && m.len() <= MAX_EXTRACT_FILE_BYTES)
        .unwrap_or(false)
}

fn is_valid_converted_docx(path: &Path) -> bool {
    is_nonempty_file(path)
        && super::docx::extract_text_from_docx(path)
            .map(|t| !t.trim().is_empty())
            .unwrap_or(false)
}

pub(in crate::services::resume) fn normalized_docx_display_name(original: &str) -> String {
    if original.trim().is_empty() {
        return "resume.docx".to_string();
    }
    let lower = original.to_ascii_lowercase();
    let (stem, ext) = if lower.ends_with(".docx") {
        (
            &original[..original.len() - 5],
            &original[original.len() - 5..],
        )
    } else if lower.ends_with(".doc") || lower.ends_with(".rtf") {
        (&original[..original.len() - 4], ".docx")
    } else {
        (original, ".docx")
    };
    let max_stem_bytes = files::MAX_SANITIZED_FILENAME_BYTES.saturating_sub(ext.len());
    let mut end = stem.len().min(max_stem_bytes);
    while end > 0 && !stem.is_char_boundary(end) {
        end -= 1;
    }
    let truncated_stem = &stem[..end];
    if truncated_stem.is_empty() {
        "resume.docx".to_string()
    } else {
        format!("{truncated_stem}{ext}")
    }
}

fn sanitize_docx_filename(name: &str) -> String {
    files::sanitize_filename(name, "resume.docx", false)
}

pub(in crate::services::resume) fn normalize_docs_batch_to_dir(
    entries: &mut [(PathBuf, String)],
    out_dir: &Path,
) {
    let mut pending: Vec<(usize, DocKind)> = Vec::new();
    for (idx, (path, _)) in entries.iter().enumerate() {
        if validate_regular_file_size(path, MAX_EXTRACT_FILE_BYTES).is_err() {
            continue;
        }
        if let Ok(kind @ (DocKind::Ole2 | DocKind::Rtf)) = super::doc::sniff_doc_kind(path) {
            pending.push((idx, kind));
        }
    }
    if pending.is_empty() {
        return;
    }

    let pending_inputs: Vec<(&Path, DocKind)> = pending
        .iter()
        .map(|&(idx, kind)| (entries[idx].0.as_path(), kind))
        .collect();
    let converted = convert_docs_batch_to_docx(&pending_inputs);

    let mut out_dir_created = false;
    for ((idx, _kind), converted_opt) in pending.into_iter().zip(converted.paths) {
        let Some(converted_path) = converted_opt else {
            continue;
        };
        if !is_valid_converted_docx(&converted_path) {
            continue;
        }
        if !out_dir_created {
            if fs::create_dir_all(out_dir).is_err() {
                return;
            }
            out_dir_created = true;
        }

        let new_display = normalized_docx_display_name(&entries[idx].1);
        let safe_docx_name = sanitize_docx_filename(&new_display);
        let dest_docx = out_dir.join(format!("{}_{}", uuid::Uuid::new_v4(), safe_docx_name));
        if atomic_copy_regular_file_bounded(&converted_path, &dest_docx, MAX_EXTRACT_FILE_BYTES)
            .is_ok()
        {
            if is_valid_converted_docx(&dest_docx) {
                entries[idx].0 = dest_docx;
                entries[idx].1 = new_display;
            } else {
                let _ = fs::remove_file(&dest_docx);
            }
        }
    }
}

pub(in crate::services::resume) fn normalize_doc_to_docx_path(
    src: &Path,
    dest_docx: &Path,
) -> bool {
    if validate_regular_file_size(src, MAX_EXTRACT_FILE_BYTES).is_err() {
        return false;
    }
    let Ok(kind @ (DocKind::Ole2 | DocKind::Rtf)) = super::doc::sniff_doc_kind(src) else {
        return false;
    };
    let Ok(converted) = convert_doc_to_docx(src, kind) else {
        return false;
    };
    if !is_valid_converted_docx(&converted.path) {
        return false;
    }
    if let Some(parent) = dest_docx.parent() {
        if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    if atomic_copy_regular_file_bounded(&converted.path, dest_docx, MAX_EXTRACT_FILE_BYTES).is_err()
    {
        return false;
    }
    if !is_valid_converted_docx(dest_docx) {
        let _ = fs::remove_file(dest_docx);
        return false;
    }
    true
}

fn batch_timeout(count: usize) -> Duration {
    let secs = (30 * count as u64).clamp(60, 300);
    Duration::from_secs(secs)
}

fn find_soffice_binary() -> Option<PathBuf> {
    for name in ["soffice", "libreoffice"] {
        if let Some(bin) = find_cli_binary(name) {
            return Some(bin);
        }
    }

    #[cfg(unix)]
    {
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                if let Ok(entries) = fs::read_dir(&dir) {
                    let mut matches: Vec<PathBuf> = entries
                        .filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| {
                            is_executable_file(p)
                                && p.file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(|n| n.starts_with("libreoffice"))
                        })
                        .collect();
                    matches.sort_by(|a, b| {
                        libreoffice_version_key(a)
                            .cmp(&libreoffice_version_key(b))
                            .then_with(|| a.cmp(b))
                    });
                    if let Some(found) = matches.pop() {
                        return Some(found);
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir("/opt") {
            let mut opt_matches: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("libreoffice")
                })
                .map(|entry| entry.path().join("program").join("soffice"))
                .filter(|cand| is_executable_file(cand))
                .collect();
            opt_matches.sort_by(|a, b| {
                let a_ver = a
                    .parent()
                    .and_then(|p| p.parent())
                    .map(libreoffice_version_key);
                let b_ver = b
                    .parent()
                    .and_then(|p| p.parent())
                    .map(libreoffice_version_key);
                a_ver.cmp(&b_ver).then_with(|| a.cmp(b))
            });
            if let Some(found) = opt_matches.pop() {
                return Some(found);
            }
        }
    }

    #[cfg(windows)]
    {
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(env_key) {
                let cand = PathBuf::from(base)
                    .join("LibreOffice")
                    .join("program")
                    .join("soffice.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }

    None
}

const SOFFICE_CHUNK_SIZE: usize = 25;

const DANGEROUS_LO_ENV_VARS: &[&str] = &["LD_PRELOAD", "LD_LIBRARY_PATH", "UNO_PATH"];

const HARDENED_REGISTRY_MODIFICATIONS_XCU: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
  <item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
  <item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop></item>
  <item oor:path="/org.openoffice.Office.Writer/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>1</value></prop></item>
</oor:items>
"#;

fn sanitize_soffice_env(cmd: &mut Command) {
    for key in DANGEROUS_LO_ENV_VARS {
        cmd.env_remove(key);
    }
}

fn write_hardened_lo_profile(profile_dir: &Path) -> std::io::Result<()> {
    let user_dir = profile_dir.join("user");
    fs::create_dir_all(&user_dir)?;
    fs::write(
        user_dir.join("registrymodifications.xcu"),
        HARDENED_REGISTRY_MODIFICATIONS_XCU,
    )
}

#[cfg(unix)]
fn libreoffice_version_key(path: &Path) -> Vec<u64> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let suffix = name.strip_prefix("libreoffice").unwrap_or(name);
    let mut parts = Vec::new();
    let mut current = String::new();
    for ch in suffix.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            if let Ok(num) = current.parse::<u64>() {
                parts.push(num);
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        if let Ok(num) = current.parse::<u64>() {
            parts.push(num);
        }
    }
    parts
}

fn run_soffice_convert(
    soffice: &Path,
    profile_dir: &Path,
    out_dir: &Path,
    staged_inputs: &[&Path],
) -> anyhow::Result<()> {
    if staged_inputs.is_empty() {
        return Ok(());
    }

    let profile_uri = path_to_file_uri(profile_dir);
    let mut first_err: Option<anyhow::Error> = None;
    for chunk in staged_inputs.chunks(SOFFICE_CHUNK_SIZE) {
        let mut cmd = Command::new(soffice);
        sanitize_soffice_env(&mut cmd);
        cmd.arg(format!("-env:UserInstallation={profile_uri}"))
            .args([
                "--headless",
                "--norestore",
                "--nolockcheck",
                "--nodefault",
                "--nofirststartwizard",
                "--convert-to",
                "docx",
                "--outdir",
            ])
            .arg(out_dir)
            .args(chunk);

        match run_command_with_timeout(&mut cmd, batch_timeout(chunk.len())) {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                if first_err.is_none() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    first_err = Some(anyhow::anyhow!(
                        "LibreOffice exited with status {}: {}",
                        output.status,
                        stderr.trim()
                    ));
                }
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.context("failed to run LibreOffice conversion"));
                }
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn path_to_file_uri(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let slash_path = stripped.replace('\\', "/");

    let mut encoded = String::with_capacity(slash_path.len() + 8);
    encoded.push_str("file://");
    if !slash_path.starts_with('/') {
        encoded.push('/');
    }
    for byte in slash_path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{:02X}", byte)),
        }
    }
    encoded
}

#[cfg(any(windows, test))]
fn ps_single_quote(s: &str) -> String {
    // PowerShell treats ASCII `'` and Unicode smart single quotes as string delimiters.
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        match ch {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => {
                out.push(ch);
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

#[cfg(windows)]
fn run_word_com_convert(pairs: &[(&Path, &Path)], work_dir: &Path) {
    if pairs.is_empty() {
        return;
    }

    let pairs_path = work_dir.join("word_pairs.txt");
    let script_path = work_dir.join("word_convert.ps1");
    let pid_path = work_dir.join("word.pid");

    let pairs_content: String = pairs
        .iter()
        .map(|(in_p, out_p)| format!("{}\t{}", in_p.to_string_lossy(), out_p.to_string_lossy()))
        .collect::<Vec<_>>()
        .join("\n");

    if fs::write(&pairs_path, pairs_content).is_err() {
        return;
    }

    // Security note:
    // - This fallback only runs on Windows when LibreOffice is unavailable.
    // - `-ExecutionPolicy Bypass` is scoped strictly to this ephemeral, generated `.ps1`
    //   file (never persists or modifies system policy) because temp files are unsigned.
    // - Runtime `Add-Type` is isolated to resolving the Word window PID via
    //   `user32.dll!GetWindowThreadProcessId` so a timed-out `WINWORD.EXE` can be killed.
    // - All interpolated paths are escaped via `ps_single_quote`; document macros are
    //   disabled with `$word.AutomationSecurity = 3` (msoAutomationSecurityForceDisable).
    let script = format!(
        r#"$ProgressPreference = 'SilentlyContinue'
$ErrorActionPreference = 'Stop'
$pairsPath = {pairs_path}
$pidPath = {pid_path}
$word = $null
try {{
    $word = New-Object -ComObject Word.Application
    $word.Visible = $false
    $word.DisplayAlerts = 0
    $word.AutomationSecurity = 3
    try {{
        Add-Type -Language CSharp -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class WinWordPidHelper {{
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
}}
"@
        [uint32]$wpid = 0
        [void][WinWordPidHelper]::GetWindowThreadProcessId([IntPtr]$word.Hwnd, [ref]$wpid)
        if ($wpid -gt 0) {{
            Set-Content -LiteralPath $pidPath -Value $wpid -Encoding ASCII
        }}
    }} catch {{ }}
    foreach ($line in Get-Content -LiteralPath $pairsPath -Encoding UTF8) {{
        if ([string]::IsNullOrWhiteSpace($line)) {{ continue }}
        $parts = $line -split "`t", 2
        if ($parts.Length -ne 2) {{ continue }}
        $doc = $null
        try {{
            $doc = $word.Documents.Open($parts[0], $false, $true)
            $doc.SaveAs2($parts[1], 16)
        }} catch {{ }} finally {{
            if ($doc -ne $null) {{ try {{ $doc.Close(0) }} catch {{ }} }}
        }}
    }}
}} finally {{
    if ($word -ne $null) {{ try {{ $word.Quit(0) }} catch {{ }} }}
}}
"#,
        pairs_path = ps_single_quote(&pairs_path.to_string_lossy()),
        pid_path = ps_single_quote(&pid_path.to_string_lossy()),
    );

    if fs::write(&script_path, script).is_err() {
        return;
    }

    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&script_path);

    if run_command_with_timeout(&mut cmd, batch_timeout(pairs.len())).is_err() {
        if let Ok(pid_str) = fs::read_to_string(&pid_path) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                let mut kill_cmd = Command::new("taskkill");
                kill_cmd.args(["/F", "/PID", &pid.to_string()]);
                no_window(&mut kill_cmd);
                let _ = kill_cmd.output();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_docx_display_name_rewrites_doc_and_rtf() {
        assert_eq!(
            normalized_docx_display_name("Naukri_BalaKumar[5y_0m].doc"),
            "Naukri_BalaKumar[5y_0m].docx"
        );
        assert_eq!(
            normalized_docx_display_name("Jane.Doe.DOC"),
            "Jane.Doe.docx"
        );
        assert_eq!(normalized_docx_display_name("cv.rtf"), "cv.docx");
        assert_eq!(normalized_docx_display_name("already.docx"), "already.docx");
        assert_eq!(normalized_docx_display_name(""), "resume.docx");
        assert_eq!(normalized_docx_display_name(".doc"), "resume.docx");

        let max_len_no_ext = "a".repeat(files::MAX_SANITIZED_FILENAME_BYTES);
        let normalized = normalized_docx_display_name(&max_len_no_ext);
        assert!(normalized.ends_with(".docx"));
        assert_eq!(normalized.len(), files::MAX_SANITIZED_FILENAME_BYTES);
        assert!(37 + normalized.len() <= 255);

        let long_utf8 = format!("a{}", "日".repeat(75));
        let normalized_utf8 = normalized_docx_display_name(&long_utf8);
        assert!(normalized_utf8.ends_with(".docx"));
        assert!(normalized_utf8.len() <= files::MAX_SANITIZED_FILENAME_BYTES);
    }

    #[test]
    fn normalize_doc_to_docx_path_skips_html_disguised_doc() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let src = dir.path().join("fake.doc");
        let dest = dir.path().join("out").join("fake.docx");
        fs::write(&src, b"<html><body><p>Resume</p></body></html>").expect("write html doc");

        assert!(!normalize_doc_to_docx_path(&src, &dest));
        assert!(!dest.exists());
    }

    #[test]
    fn normalize_docs_batch_to_dir_leaves_html_untouched_and_skips_empty_out_dir() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let src = dir.path().join("html_resume.doc");
        fs::write(&src, b"<!DOCTYPE html><html><body>Jane Doe</body></html>")
            .expect("write html doc");

        let out_dir = dir.path().join("normalized");
        let mut entries = vec![(src.clone(), "html_resume.doc".to_string())];

        normalize_docs_batch_to_dir(&mut entries, &out_dir);

        assert!(!out_dir.exists());
        assert_eq!(entries[0].0, src);
        assert_eq!(entries[0].1, "html_resume.doc");
    }

    #[test]
    fn write_hardened_lo_profile_disables_macros_and_external_links() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let profile_dir = dir.path().join("lo_profile");
        write_hardened_lo_profile(&profile_dir).expect("write hardened profile");

        let xcu_path = profile_dir.join("user").join("registrymodifications.xcu");
        let xml = fs::read_to_string(&xcu_path).expect("read registrymodifications.xcu");
        assert!(xml.contains("DisableMacrosExecution"));
        assert!(xml.contains("<value>true</value>"));
        assert!(xml.contains("MacroSecurityLevel"));
        assert!(xml.contains("<value>3</value>"));
        assert!(xml.contains("BlockUntrustedRefererLinks"));
        assert!(xml.contains("/org.openoffice.Office.Writer/Content/Update"));
        assert!(xml.contains("oor:name=\"Link\""));
        assert!(xml.contains("<value>1</value>"));
    }

    #[test]
    fn sanitize_soffice_env_removes_dangerous_vars() {
        use std::ffi::OsStr;

        let mut cmd = Command::new("soffice");
        cmd.env("LD_PRELOAD", "/tmp/evil.so")
            .env("LD_LIBRARY_PATH", "/tmp/evil")
            .env("UNO_PATH", "/tmp/uno")
            .env("SAFE_LO_VAR", "keep");

        sanitize_soffice_env(&mut cmd);

        let envs: Vec<(&OsStr, Option<&OsStr>)> = cmd.get_envs().collect();
        for key in DANGEROUS_LO_ENV_VARS {
            assert_eq!(
                envs.iter().find(|(k, _)| *k == OsStr::new(key)),
                Some(&(OsStr::new(key), None)),
                "expected {key} to be explicitly removed"
            );
        }
        assert_eq!(
            envs.iter().find(|(k, _)| *k == OsStr::new("SAFE_LO_VAR")),
            Some(&(OsStr::new("SAFE_LO_VAR"), Some(OsStr::new("keep"))))
        );
    }

    #[test]
    fn ps_single_quote_escapes_ascii_and_unicode_single_quotes() {
        assert_eq!(
            ps_single_quote("C:\\plain\\file.doc"),
            "'C:\\plain\\file.doc'"
        );
        assert_eq!(ps_single_quote("a'b"), "'a''b'");
        assert_eq!(ps_single_quote("a\u{2018}b"), "'a\u{2018}\u{2018}b'");
        assert_eq!(ps_single_quote("a\u{2019}b"), "'a\u{2019}\u{2019}b'");
        assert_eq!(ps_single_quote("a\u{201A}b"), "'a\u{201A}\u{201A}b'");
        assert_eq!(ps_single_quote("a\u{201B}b"), "'a\u{201B}\u{201B}b'");
    }

    #[test]
    fn run_soffice_convert_propagates_error() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("sample.doc");
        fs::write(&src, b"dummy").unwrap();
        let missing_bin = dir.path().join("does-not-exist-soffice");
        let err = run_soffice_convert(&missing_bin, dir.path(), dir.path(), &[src.as_path()])
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("failed to run LibreOffice conversion"),
            "unexpected error: {err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn normalize_doc_to_docx_path_rejects_symlink_and_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.rtf");
        fs::write(&target, br"{\rtf1\ansi Hello}").unwrap();
        let link = dir.path().join("link.rtf");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let dest = dir.path().join("out.docx");
        assert!(!normalize_doc_to_docx_path(&link, &dest));
        assert!(!dest.exists());

        let big = dir.path().join("big.rtf");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_EXTRACT_FILE_BYTES + 1).unwrap();
        drop(f);
        assert!(!normalize_doc_to_docx_path(&big, &dest));
        assert!(!dest.exists());
    }
}

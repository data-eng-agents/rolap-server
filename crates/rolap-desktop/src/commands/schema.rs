//! Local schema-file service (SCHEMA_PLAN.md P1, SCHEMA_SPEC.md §5.1).
//!
//! Desktop-local operations ONLY: well-formedness/shape validation (L1/L2),
//! file I/O, versioned archive, path guard. Anything needing the semantic
//! model, the MDX parser, or a live datasource (L3/L3b/L4, draft compile,
//! role preview) lives in rolap-server as mgmt IPC methods and is reached
//! through `validate_schema_remote` in `commands/mod.rs` (degraded when the
//! server is unreachable — FINAL-AUDIT F1/F7).
//!
//! Archive base is pinned, never process CWD (FINAL-AUDIT F11): resolved by
//! walking up from the canonicalized schema path to the first ancestor
//! containing a `schemas/` directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use sha2::{Digest, Sha256};

use super::cmd_err;

/// Archive dir name, relative to the pinned workspace root.
pub const ARCHIVE_DIR_NAME: &str = "archive/xmla";
/// Archive metadata schema version.
pub const META_VERSION: u32 = 1;
/// Retention: newest N versions kept per file.
pub const RETENTION_PER_FILE: usize = 50;
/// API version of the local validation report shape.
pub const LOCAL_API_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaKind {
    Yaml,
    Xml,
}

impl SchemaKind {
    pub fn detect(path: &Path) -> Option<Self> {
        match path.extension().and_then(|e| e.to_str()) {
            Some("yaml") | Some("yml") => Some(SchemaKind::Yaml),
            Some("xml") => Some(SchemaKind::Xml),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            SchemaKind::Yaml => "yaml",
            SchemaKind::Xml => "xml",
        }
    }
}

/// Workspace root for schema file resolution.
///
/// `ROLAP_WORKSPACE_ROOT` wins (tests, dev). Otherwise the process working
/// directory is walked upwards to the first ancestor with a `schemas/`
/// directory, then to the repository root (`.git`), and only then does it
/// fall back to the working directory itself.
///
/// The walk matters: `schema:` paths in `OlapAssist.yaml` are repository
/// relative (`schemas/examples/foodmart_cube.yaml`), while the desktop is
/// normally launched from `crates/rolap-desktop`. Using the bare working
/// directory left Schema Studio's file list empty and logged
/// "parent directory does not exist: ...\\crates\\rolap-desktop\\schemas\\examples"
/// from `get_cube_graph` - a loaded model with nothing selectable.
///
/// Never used for the archive base directly — see [`archive_base_for`] (F11).
pub fn workspace_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("ROLAP_WORKSPACE_ROOT") {
        return PathBuf::from(explicit);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    discover_workspace_root(&cwd)
}

/// Pure half of [`workspace_root`], so the ancestor walk is testable.
pub fn discover_workspace_root(start: &Path) -> PathBuf {
    for ancestor in start.ancestors() {
        if ancestor.join("schemas").is_dir() {
            return ancestor.to_path_buf();
        }
    }
    for ancestor in start.ancestors() {
        if ancestor.join(".git").exists() {
            return ancestor.to_path_buf();
        }
    }
    start.to_path_buf()
}

/// Resolve a user-supplied path to a canonical absolute path inside `root`.
///
/// Rejects absolute escapes and `..` traversal outside the root. For files
/// that do not exist yet (explicit saves of new paths), the parent must
/// exist inside the root.
/// `command` is only used to label failures in the log, so the entry says
/// which command failed rather than just that something did.
pub fn resolve_schema_path(root: &Path, path: &str, command: &str) -> Result<PathBuf, String> {
    if path.is_empty() {
        return Err("empty schema path".to_string());
    }
    let root_canon = root
        .canonicalize()
        .map_err(|e| cmd_err(command, format!("workspace root not accessible: {e}")))?;
    let candidate = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        root.join(path)
    };
    let canonical = if candidate.exists() {
        candidate
            .canonicalize()
            .map_err(|e| cmd_err(command, format!("cannot resolve path: {e}")))?
    } else {
        let parent = candidate.parent().ok_or("path has no parent")?;
        if !parent.exists() {
            return Err(format!(
                "parent directory does not exist: {}",
                parent.display()
            ));
        }
        let parent_canon = parent
            .canonicalize()
            .map_err(|e| cmd_err(command, format!("cannot resolve parent: {e}")))?;
        if !parent_canon.starts_with(&root_canon) {
            return Err(format!("path traversal detected: {path}"));
        }
        let name = candidate.file_name().ok_or("path has no file name")?;
        parent_canon.join(name)
    };
    if !canonical.starts_with(&root_canon) {
        return Err(format!("path traversal detected: {path}"));
    }
    Ok(canonical)
}

/// Pinned archive base for a canonical schema path (F11).
///
/// Walks up to the first ancestor containing a `schemas/` directory; falls
/// back to `OlapAssist.yaml` / `.git` markers, then the workspace root.
pub fn archive_base_for(canonical_schema_path: &Path, workspace_root: &Path) -> PathBuf {
    let mut anchor: Option<PathBuf> = None;
    if let Some(parent) = canonical_schema_path.parent() {
        for ancestor in parent.ancestors() {
            if ancestor.join("schemas").is_dir() {
                anchor = Some(ancestor.to_path_buf());
                break;
            }
        }
    }
    if anchor.is_none() {
        let ws = workspace_root;
        for marker in ["schemas", "OlapAssist.yaml", ".git"] {
            if ws.join(marker).exists() {
                anchor = Some(ws.to_path_buf());
                break;
            }
        }
    }
    anchor
        .unwrap_or_else(|| workspace_root.to_path_buf())
        .join(ARCHIVE_DIR_NAME)
}

/// Workspace-relative display path (forward slashes) for a canonical path.
pub fn display_path(root_canon: &Path, abs: &Path) -> String {
    abs.strip_prefix(root_canon)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| abs.to_string_lossy().to_string())
}

fn utc_stamp() -> String {
    Utc::now().format("%Y%m%d-%H%M%S").to_string()
}

fn author() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "unknown".to_string())
}

pub fn content_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub fn diff_summary(old: &str, new: &str) -> String {
    if old.is_empty() {
        return "initial".to_string();
    }
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    // Cheap LCS-free estimate: lines added/removed by multiset difference.
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for l in &old_lines {
        *counts.entry(l).or_default() -= 1;
    }
    for l in &new_lines {
        *counts.entry(l).or_default() += 1;
    }
    let added: usize = counts
        .values()
        .filter(|&&v| v > 0)
        .map(|&v| v as usize)
        .sum();
    let removed: usize = counts
        .values()
        .filter(|&&v| v < 0)
        .map(|&v| (-v) as usize)
        .sum();
    format!("+{added} −{removed} lines")
}

/// Recursively collect schema files under `schemas/` and `shared/`.
pub fn collect_schema_files(root_canon: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for top in ["schemas", "shared"] {
        let base = root_canon.join(top);
        if base.is_dir() {
            walk_dir(&base, root_canon, &mut out);
        }
    }
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    out
}

fn walk_dir(dir: &Path, root_canon: &Path, out: &mut Vec<serde_json::Value>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_dir(&p, root_canon, out);
        } else if SchemaKind::detect(&p).is_some() {
            out.push(serde_json::json!({
                "path": display_path(root_canon, &p),
                "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "kind": SchemaKind::detect(&p).map(|k| k.as_str()).unwrap_or("unknown"),
            }));
        }
    }
}

// ---------------------------------------------------------------------------
// L1/L2 local validation
// ---------------------------------------------------------------------------

fn err(line: usize, col: usize, message: String) -> serde_json::Value {
    serde_json::json!({ "line": line, "col": col, "message": message, "severity": "error" })
}

/// Byte offset → 1-indexed (line, col).
fn offset_to_line_col(text: &str, offset: usize) -> (usize, usize) {
    let upto = &text[..offset.min(text.len())];
    let line = upto.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = upto
        .rsplit('\n')
        .next()
        .map(|l| l.chars().count() + 1)
        .unwrap_or(1);
    (line, col)
}

fn yaml_location(yaml_err: &serde_yaml::Error) -> (usize, usize) {
    match yaml_err.location() {
        Some(loc) => (loc.line(), loc.column()),
        None => (1, 1),
    }
}

fn find_best_line(content: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 1;
    }
    content
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(needle))
        .map(|(idx, _)| idx + 1)
        .unwrap_or(1)
}

fn find_semantic_error_line(content: &str, path: &str, message: &str) -> usize {
    for part in path.split('>').rev() {
        if let Some(start) = part.find('\'') {
            if let Some(end) = part[start + 1..].find('\'') {
                let name = &part[start + 1..start + 1 + end];
                let line = find_best_line(content, name);
                if line > 1 {
                    return line;
                }
            }
        }
    }
    for kw in ["datasource:", "fact_table:", "grain:", "semi_additive:", "offset:", "row_security:"] {
        if path.contains(kw.trim_end_matches(':')) || message.contains(kw.trim_end_matches(':')) {
            let line = find_best_line(content, kw);
            if line > 1 {
                return line;
            }
        }
    }
    1
}

/// Prepare a validation copy where unexpanded `ref:` conformed dimensions are
/// given a synthetic name and no conflicting local table, while recording any
/// invalid `ref:` entries as L2 errors.
fn normalize_ref_dimensions(
    mut value: serde_yaml::Value,
    l2: &mut Vec<serde_json::Value>,
) -> serde_yaml::Value {
    let cube_key = serde_yaml::Value::String("cube".to_string());
    let dims_key = serde_yaml::Value::String("dimensions".to_string());
    let ref_key = serde_yaml::Value::String("ref".to_string());
    let name_key = serde_yaml::Value::String("name".to_string());

    if let Some(root) = value.as_mapping_mut() {
        if let Some(cube) = root.get_mut(&cube_key).and_then(|c| c.as_mapping_mut()) {
            if let Some(dims) = cube.get_mut(&dims_key).and_then(|d| d.as_sequence_mut()) {
                for (idx, d) in dims.iter_mut().enumerate() {
                    if let Some(dm) = d.as_mapping_mut() {
                        if let Some(ref_val) = dm.remove(&ref_key) {
                            let ref_str = ref_val.as_str().unwrap_or("").trim();
                            if ref_str.is_empty() {
                                l2.push(err(
                                    1,
                                    1,
                                    "conformed dimension `ref` must be a non-empty schema path"
                                        .to_string(),
                                ));
                            }
                            let has_name = dm
                                .get(&name_key)
                                .and_then(|n| n.as_str())
                                .is_some_and(|n| !n.trim().is_empty());
                            if !has_name {
                                let stem = ref_str
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or("conformed")
                                    .trim_end_matches(".yaml")
                                    .trim_end_matches(".yml");
                                dm.insert(
                                    name_key.clone(),
                                    serde_yaml::Value::String(format!("__ref_{idx}_{stem}")),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    value
}

fn format_semantic_yaml_err(raw: &str) -> String {
    if raw.contains("Relationship")
        || raw.contains("relationship")
        || raw.contains("many_to_many")
    {
        format!("invalid relationship: {raw}")
    } else {
        raw.to_string()
    }
}

/// L1+L2 for YAML. Returns (l1_errors, l2_errors, warnings).
///
/// L1 checks YAML syntax and the top-level `cube:` mapping. L2 delegates
/// structural and semantic validation directly to `rolap_semantic::SemanticModel::load_str`
/// so editor diagnostics match the runtime engine rules.
fn check_yaml(
    content: &str,
) -> (
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
) {
    let mut l1 = Vec::new();
    let mut l2 = Vec::new();
    let warnings = Vec::new();
    let value: serde_yaml::Value = match serde_yaml::from_str(content) {
        Ok(v) => v,
        Err(e) => {
            let (line, col) = yaml_location(&e);
            l1.push(err(line, col, format!("YAML parse error: {e}")));
            return (l1, l2, warnings);
        }
    };
    let mapping = match value.as_mapping() {
        Some(m) => m,
        None => {
            l1.push(err(
                1,
                1,
                "Root must be a mapping with a `cube:` key".to_string(),
            ));
            return (l1, l2, warnings);
        }
    };
    let cube_key = serde_yaml::Value::String("cube".to_string());
    let cube = match mapping.get(&cube_key).and_then(|c| c.as_mapping()) {
        Some(c) => c,
        None => {
            l1.push(err(1, 1, "Root must contain a `cube:` mapping".to_string()));
            return (l1, l2, warnings);
        }
    };

    if cube
        .get(serde_yaml::Value::String("name".to_string()))
        .and_then(|v| v.as_str())
        .is_none_or(|n| n.trim().is_empty())
    {
        l2.push(err(
            find_best_line(content, "name:"),
            1,
            "cube.name is required and must not be empty".to_string(),
        ));
    }

    let has_ref_dims = cube
        .get(serde_yaml::Value::String("dimensions".to_string()))
        .and_then(|v| v.as_sequence())
        .is_some_and(|dims| {
            dims.iter().any(|d| {
                d.as_mapping().is_some_and(|m| {
                    m.contains_key(serde_yaml::Value::String("ref".to_string()))
                })
            })
        });

    let normalized_text = if has_ref_dims {
        let normalized_val = normalize_ref_dimensions(value, &mut l2);
        match serde_yaml::to_string(&normalized_val) {
            Ok(s) => s,
            Err(e) => {
                l2.push(err(1, 1, format!("Schema serialization failed: {e}")));
                return (l1, l2, warnings);
            }
        }
    } else {
        content.to_string()
    };

    // Capture exact YAML (line, col) locations when serde_yaml rejects an enum/field type.
    if let Err(yaml_err) = serde_yaml::from_str::<rolap_semantic::SchemaFile>(&normalized_text) {
        let (line, col) = if has_ref_dims {
            (1, 1)
        } else {
            yaml_location(&yaml_err)
        };
        l2.push(err(line, col, format_semantic_yaml_err(&yaml_err.to_string())));
        return (l1, l2, warnings);
    }

    match rolap_semantic::SemanticModel::load_str(&normalized_text, "<editor>") {
        Ok(_) => {}
        Err(rolap_semantic::Error::Validation(errs)) => {
            for ve in errs {
                let line = find_semantic_error_line(content, &ve.path, &ve.message);
                l2.push(err(
                    line,
                    1,
                    format!("[{}] {}: {}", ve.rule, ve.path, ve.message),
                ));
            }
        }
        Err(rolap_semantic::Error::Yaml { message, .. }) => {
            l2.push(err(1, 1, format_semantic_yaml_err(&message)));
        }
        Err(other) => {
            l2.push(err(1, 1, other.to_string()));
        }
    }

    (l1, l2, warnings)
}

/// L1+L2 for XML. Well-formedness via quick-xml streaming; shape via a
/// lightweight element/attribute scan.
fn check_xml(
    content: &str,
) -> (
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
    Vec<serde_json::Value>,
) {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut l1 = Vec::new();
    let mut l2 = Vec::new();
    let warnings = Vec::new();
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut root: Option<String> = None;
    let mut has_cube = false;
    let mut cube_has_name = false;
    let mut cube_has_table = false;
    // Stack of open (non-empty) elements, for the "Table inside Cube" check.
    let mut stack: Vec<String> = Vec::new();
    let valid_aggs = ["sum", "count", "avg", "min", "max", "distinct-count"];
    let mut failed = false;

    macro_rules! check_element {
        ($e:expr) => {{
            let raw = $e.name().as_ref().to_string();
            let local = raw.rsplit(':').next().unwrap_or(&raw).to_string();
            if root.is_none() {
                root = Some(local.clone());
            }
            let attrs: Vec<(String, String)> = $e
                .attributes()
                .flatten()
                .map(|a| (a.key.as_ref().to_string(), a.value.to_string()))
                .collect();
            let attr = |k: &str| attrs.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone());
            match local.as_str() {
                "Cube" => {
                    has_cube = true;
                    if attr("name").map(|n| !n.trim().is_empty()).unwrap_or(false) {
                        cube_has_name = true;
                    } else {
                        l2.push(err(1, 1, "Cube name attribute is required".to_string()));
                    }
                }
                "Table" => {
                    if stack.last().map(|s| s == "Cube").unwrap_or(false) {
                        cube_has_table = true;
                    }
                }
                "Dimension" => {
                    if attr("name").map(|n| n.trim().is_empty()).unwrap_or(true) {
                        l2.push(err(1, 1, "Dimension name is required".to_string()));
                    }
                }
                "Hierarchy" => {
                    if attr("name").map(|n| n.trim().is_empty()).unwrap_or(true) {
                        l2.push(err(1, 1, "Hierarchy name is required".to_string()));
                    }
                }
                "Level" => {
                    let ok_name = attr("name").map(|n| !n.trim().is_empty()).unwrap_or(false);
                    let ok_col = attr("column")
                        .map(|n| !n.trim().is_empty())
                        .unwrap_or(false);
                    if !ok_name || !ok_col {
                        l2.push(err(1, 1, "Level requires name and column".to_string()));
                    }
                }
                "Measure" => {
                    let ok_name = attr("name").map(|n| !n.trim().is_empty()).unwrap_or(false);
                    let ok_col = attr("column")
                        .map(|n| !n.trim().is_empty())
                        .unwrap_or(false);
                    let agg = attr("aggregator").unwrap_or_default();
                    if !ok_name || !ok_col {
                        l2.push(err(1, 1, "Measure requires name and column".to_string()));
                    }
                    if !valid_aggs.contains(&agg.as_str()) {
                        l2.push(err(1, 1, format!("Invalid aggregator \"{agg}\"")));
                    }
                }
                _ => {}
            }
            local
        }};
    }

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) => {
                let local = check_element!(e);
                stack.push(local);
            }
            Ok(Event::Empty(e)) => {
                check_element!(e);
            }
            Ok(Event::End(e)) => {
                let raw = e.name().as_ref().to_string();
                let local = raw.rsplit(':').next().unwrap_or(&raw).to_string();
                if stack.last().map(|s| s == &local).unwrap_or(false) {
                    stack.pop();
                }
            }
            Ok(_) => {}
            Err(e) => {
                let (line, col) = offset_to_line_col(content, reader.buffer_position() as usize);
                l1.push(err(line, col, format!("XML parse error: {e}")));
                failed = true;
                break;
            }
        }
        buf.clear();
    }
    if !failed {
        match root.as_deref() {
            Some("Schema") => {}
            other => l1.push(err(
                1,
                1,
                format!(
                    "Root element must be <Schema>, got <{}>",
                    other.unwrap_or("?")
                ),
            )),
        }
        if !has_cube {
            l2.push(err(
                1,
                1,
                "Schema must contain at least one <Cube>".to_string(),
            ));
        } else if !cube_has_table {
            l2.push(err(1, 1, "Cube must declare its fact <Table>".to_string()));
        }
        let _ = cube_has_name;
    }
    (l1, l2, warnings)
}

fn check_block(
    level: &str,
    name: &str,
    errors: Vec<serde_json::Value>,
    warnings: Vec<serde_json::Value>,
) -> serde_json::Value {
    let mut all = errors;
    for mut w in warnings {
        if let Some(map) = w.as_object_mut() {
            map.insert("severity".to_string(), serde_json::json!("warning"));
        }
        all.push(w);
    }
    let passed = !all
        .iter()
        .any(|e| e.get("severity").and_then(|s| s.as_str()) == Some("error"));
    serde_json::json!({
        "level": level,
        "origin": "local",
        "name": name,
        "passed": passed,
        "errors": all,
    })
}

/// Run L1+L2 locally. `kind` is "xml"|"yaml" (detected from path if empty).
pub fn validate_local_report(path: &str, content: &str, kind_hint: &str) -> serde_json::Value {
    let kind = if kind_hint == "xml" || kind_hint == "yaml" {
        kind_hint.to_string()
    } else if path.ends_with(".xml") {
        "xml".to_string()
    } else {
        "yaml".to_string()
    };
    let (l1e, l2e, warns) = if kind == "xml" {
        check_xml(content)
    } else {
        check_yaml(content)
    };
    let l1 = check_block(
        "L1",
        if kind == "xml" {
            "XML well-formedness"
        } else {
            "YAML parse"
        },
        l1e,
        vec![],
    );
    let l2 = check_block("L2", "Shape", l2e, warns);
    let ok = l1["passed"].as_bool().unwrap_or(false) && l2["passed"].as_bool().unwrap_or(false);
    serde_json::json!({
        "ok": ok,
        "degraded": false,
        "api_version": LOCAL_API_VERSION,
        "checks": [l1, l2],
    })
}

// ---------------------------------------------------------------------------
// Archive
// ---------------------------------------------------------------------------

pub struct ArchiveOutcome {
    pub bak_path: String,
    pub meta_path: String,
}

/// Archive the current bytes of `abs_path` into the pinned base.
/// Returns workspace-relative display paths.
pub fn archive_current(
    root_canon: &Path,
    abs_path: &Path,
    current_bytes: &[u8],
    diff_summary_text: &str,
    validation_passed: Option<bool>,
    physical_check: &str,
    command: &str,
) -> Result<ArchiveOutcome, String> {
    let base = archive_base_for(abs_path, root_canon);
    std::fs::create_dir_all(&base)
        .map_err(|e| cmd_err(command, format!("cannot create archive dir: {e}")))?;
    let basename = abs_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or("schema path has no file name")?;
    let stem = format!("{basename}.{}.bak", utc_stamp());
    let mut bak = base.join(&stem);
    let mut n = 0;
    while bak.exists() {
        n += 1;
        bak = base.join(format!("{stem}-{n:02}.bak"));
    }
    std::fs::write(&bak, current_bytes)
        .map_err(|e| cmd_err(command, format!("archive write failed: {e}")))?;
    let meta_path = PathBuf::from(format!("{}.meta.json", bak.to_string_lossy()));
    let meta = serde_json::json!({
        "v": META_VERSION,
        "timestamp": Utc::now().to_rfc3339(),
        "author": author(),
        "source_path": display_path(root_canon, abs_path),
        "diff_summary": diff_summary_text,
        "validation_passed": validation_passed,
        "physical_check": physical_check,
        "file_size_bytes": current_bytes.len(),
        "content_hash": format!("sha256:{}", content_hash(current_bytes)),
    });
    std::fs::write(
        &meta_path,
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )
    .map_err(|e| cmd_err(command, format!("archive meta write failed: {e}")))?;
    enforce_retention(&base, &basename);
    Ok(ArchiveOutcome {
        bak_path: display_path(root_canon, &bak),
        meta_path: display_path(root_canon, &meta_path),
    })
}

/// Keep newest RETENTION_PER_FILE `.bak` versions per basename (FIFO by name;
/// timestamp stems sort chronologically).
pub fn enforce_retention(base: &Path, basename: &str) {
    let prefix = format!("{basename}.");
    let mut baks: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        for e in entries.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(&prefix) && name.ends_with(".bak") {
                    baks.push(p);
                }
            }
        }
    }
    baks.sort();
    while baks.len() > RETENTION_PER_FILE {
        if let Some(oldest) = baks.first().cloned() {
            baks.remove(0);
            let _ = std::fs::remove_file(&oldest);
            let meta = PathBuf::from(format!("{}.meta.json", oldest.to_string_lossy()));
            let _ = std::fs::remove_file(meta);
        } else {
            break;
        }
    }
}

/// List archives for `abs_path`, newest first.
pub fn list_archives(root_canon: &Path, abs_path: &Path) -> Vec<serde_json::Value> {
    let base = archive_base_for(abs_path, root_canon);
    let basename = abs_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let prefix = format!("{basename}.");
    let mut baks: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&base) {
        for e in entries.flatten() {
            let p = e.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(&prefix) && name.ends_with(".bak") {
                    baks.push(p);
                }
            }
        }
    }
    baks.sort();
    baks.reverse();
    baks.into_iter()
        .map(|bak| {
            let meta_path = PathBuf::from(format!("{}.meta.json", bak.to_string_lossy()));
            let (author, diff_summary, validation_passed, timestamp) =
                std::fs::read_to_string(&meta_path)
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .map(|m| {
                        (
                            m["author"].as_str().unwrap_or("unknown").to_string(),
                            m["diff_summary"].as_str().unwrap_or("").to_string(),
                            m["validation_passed"].as_bool().unwrap_or(false),
                            m["timestamp"].as_str().unwrap_or("").to_string(),
                        )
                    })
                    .unwrap_or(("unknown".to_string(), String::new(), false, String::new()));
            serde_json::json!({
                "timestamp": timestamp,
                "bak_path": display_path(root_canon, &bak),
                "meta_path": display_path(root_canon, &meta_path),
                "author": author,
                "diff_summary": diff_summary,
                "validation_passed": validation_passed,
            })
        })
        .collect()
}

/// Atomic write: temp file in same dir + rename.
pub fn write_atomic(abs_path: &Path, content: &str, command: &str) -> Result<(), String> {
    let tmp = abs_path.with_extension("tmp.rolap-write");
    std::fs::write(&tmp, content).map_err(|e| cmd_err(command, format!("write failed: {e}")))?;
    std::fs::rename(&tmp, abs_path)
        .map_err(|e| cmd_err(command, format!("atomic rename failed: {e}")))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tauri commands (local)
// ---------------------------------------------------------------------------

/// Read a schema file. Fixes B2 (destructive read) — this command never writes.
#[tauri::command]
pub fn read_schema_file(path: String) -> Result<serde_json::Value, String> {
    let root = workspace_root();
    let abs = resolve_schema_path(&root, &path, "read_schema_file")?;
    let kind = SchemaKind::detect(&abs)
        .ok_or_else(|| format!("unsupported schema extension (want .yaml/.yml/.xml): {path}"))?;
    let content = std::fs::read_to_string(&abs)
        .map_err(|e| cmd_err("read_schema_file", format!("cannot read {path}: {e}")))?;
    let root_canon = root.canonicalize().unwrap_or(root);
    Ok(serde_json::json!({
        "path": display_path(&root_canon, &abs),
        "name": abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        "kind": kind.as_str(),
        "content": content,
    }))
}

/// List schema files (glob `schemas/` + `shared/`). Fixes B1/B8.
#[tauri::command]
pub fn list_schema_files() -> Result<serde_json::Value, String> {
    let root = workspace_root();
    let root_canon = root.canonicalize().map_err(|e| {
        cmd_err(
            "list_schema_files",
            format!("workspace root not accessible: {e}"),
        )
    })?;
    Ok(serde_json::json!({ "files": collect_schema_files(&root_canon) }))
}

/// L1+L2 validation only. Never touches the network.
#[tauri::command]
pub fn validate_local(path: String, content: String) -> Result<serde_json::Value, String> {
    Ok(validate_local_report(&path, &content, ""))
}

/// List archive versions for a schema file, newest first.
#[tauri::command]
pub fn list_schema_archive(path: String) -> Result<serde_json::Value, String> {
    let root = workspace_root();
    let root_canon = root.canonicalize().map_err(|e| {
        cmd_err(
            "list_schema_archive",
            format!("workspace root not accessible: {e}"),
        )
    })?;
    let abs = resolve_schema_path(&root, &path, "list_schema_archive")?;
    Ok(serde_json::json!({ "archives": list_archives(&root_canon, &abs) }))
}

/// Restore an archive version. Re-archives current content first
/// (non-destructive) and verifies the backup hash from its meta file.
#[tauri::command]
pub fn restore_schema_archive(
    path: String,
    archive_path: String,
) -> Result<serde_json::Value, String> {
    let root = workspace_root();
    let root_canon = root.canonicalize().map_err(|e| {
        cmd_err(
            "restore_schema_archive",
            format!("workspace root not accessible: {e}"),
        )
    })?;
    let abs = resolve_schema_path(&root, &path, "restore_schema_archive")?;
    let bak = resolve_schema_path(&root, &archive_path, "restore_schema_archive")?;
    // The backup must live inside the pinned archive base (abuse guard).
    let base = archive_base_for(&abs, &root_canon);
    if !bak.starts_with(&base) {
        return Err("archive path is outside the archive directory".to_string());
    }
    let bak_bytes = std::fs::read(&bak).map_err(|e| {
        cmd_err(
            "restore_schema_archive",
            format!("cannot read archive: {e}"),
        )
    })?;
    // Verify hash against meta when present.
    let meta_path = PathBuf::from(format!("{}.meta.json", bak.to_string_lossy()));
    if let Ok(meta_text) = std::fs::read_to_string(&meta_path) {
        if let Ok(meta) = serde_json::from_str::<serde_json::Value>(&meta_text) {
            if let Some(expected) = meta.get("content_hash").and_then(|h| h.as_str()) {
                let actual = format!("sha256:{}", content_hash(&bak_bytes));
                if expected != actual {
                    return Err("archive hash mismatch — backup may be tampered".to_string());
                }
            }
        }
    }
    // Re-archive current content first (restore is non-destructive).
    if abs.exists() {
        let current = std::fs::read(&abs).unwrap_or_default();
        let restored = String::from_utf8_lossy(&bak_bytes).to_string();
        let existing = String::from_utf8_lossy(&current).to_string();
        if restored != existing {
            let summary = diff_summary(&existing, &restored);
            archive_current(
                &root_canon,
                &abs,
                &current,
                &summary,
                None,
                "not-run",
                "restore_schema_archive",
            )?;
        }
    }
    write_atomic(
        &abs,
        &String::from_utf8_lossy(&bak_bytes),
        "restore_schema_archive",
    )?;
    Ok(serde_json::json!({
        "success": true,
        "bak_path": display_path(&root_canon, &bak),
    }))
}

// ---------------------------------------------------------------------------
// Entity extraction (feeds the model tree, star canvas and inspector)
// ---------------------------------------------------------------------------

fn y_str<'a>(m: &'a serde_yaml::Mapping, k: &str) -> Option<&'a str> {
    m.get(serde_yaml::Value::String(k.to_string()))
        .and_then(|v| v.as_str())
}

fn y_bool(m: &serde_yaml::Mapping, k: &str) -> bool {
    m.get(serde_yaml::Value::String(k.to_string()))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn y_seq<'a>(m: &'a serde_yaml::Mapping, k: &str) -> Option<&'a Vec<serde_yaml::Value>> {
    m.get(serde_yaml::Value::String(k.to_string()))
        .and_then(|v| v.as_sequence())
}

fn y_str_list(m: &serde_yaml::Mapping, k: &str) -> Vec<String> {
    y_seq(m, k)
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Extract cube entities from a YAML semantic model.
///
/// This is the local half of the P2 "entity parse" layer described in
/// XMLA_PLAN.md §1.1: pure `serde_yaml`, no semantic-model or connector
/// dependency, so the star canvas and model tree work with the server
/// stopped. L3/L4 correctness is still the server's call.
pub fn extract_cube_graph(
    content: &str,
    source_path: &str,
    command: &str,
) -> Result<serde_json::Value, String> {
    let value: serde_yaml::Value = serde_yaml::from_str(content)
        .map_err(|e| cmd_err(command, format!("YAML parse error in {source_path}: {e}")))?;
    let root = value.as_mapping().ok_or("root must be a mapping")?;
    let cube = root
        .get(serde_yaml::Value::String("cube".to_string()))
        .and_then(|c| c.as_mapping())
        .ok_or("root must contain a `cube:` mapping")?;

    let measures: Vec<serde_json::Value> = y_seq(cube, "measures")
        .map(|seq| {
            seq.iter()
                .filter_map(|m| m.as_mapping())
                .map(|m| {
                    let calculated = y_bool(m, "calculated");
                    serde_json::json!({
                        "name": y_str(m, "name").unwrap_or(""),
                        "column": y_str(m, "column"),
                        "aggregation": if calculated {
                            "calculated"
                        } else {
                            y_str(m, "aggregation").unwrap_or("")
                        },
                        "expression": if calculated { y_str(m, "expression") } else { None },
                        "folder": y_str(m, "folder"),
                        "hidden": y_bool(m, "hidden"),
                        "offset": y_str(m, "offset"),
                        "offset_key": y_str(m, "offset_key"),
                        "exclude_dimensions": y_str_list(m, "exclude_dimensions"),
                        "semi_additive": y_str(m, "semi_additive"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let dimensions: Vec<serde_json::Value> = y_seq(cube, "dimensions")
        .map(|seq| {
            seq.iter()
                .filter_map(|d| d.as_mapping())
                .map(|m| {
                    let join = m
                        .get(serde_yaml::Value::String("join".to_string()))
                        .and_then(|j| j.as_mapping());
                    let hierarchies: Vec<serde_json::Value> = y_seq(m, "hierarchies")
                        .map(|hs| {
                            hs.iter()
                                .filter_map(|h| h.as_mapping())
                                .map(|h| {
                                    serde_json::json!({
                                        "name": y_str(h, "name").unwrap_or(""),
                                        "levels": y_seq(h, "levels")
                                            .map(|ls| ls.iter().filter_map(|l| l.as_mapping())
                                                .map(|l| serde_json::json!({
                                                    "name": y_str(l, "name").unwrap_or(""),
                                                    "column": y_str(l, "column").unwrap_or(""),
                                                    "time_part": y_str(l, "time_part"),
                                                }))
                                                .collect::<Vec<_>>())
                                            .unwrap_or_default(),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    serde_json::json!({
                        "name": y_str(m, "name").unwrap_or(""),
                        "table": y_str(m, "table"),
                        "ref": y_str(m, "ref"),
                        "is_calendar": y_bool(m, "is_calendar"),
                        "py_day_column": y_str(m, "py_day_column"),
                        "join": join.map(|j| serde_json::json!({
                            "fact_column": y_str(j, "fact_column").unwrap_or(""),
                            "dim_column": y_str(j, "dim_column").unwrap_or(""),
                            "relationship": y_str(j, "relationship").unwrap_or(""),
                        })),
                        "hierarchies": hierarchies,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let roles: Vec<serde_json::Value> = y_seq(cube, "roles")
        .map(|seq| {
            seq.iter()
                .filter_map(|r| r.as_mapping())
                .map(|r| {
                    let rs = r
                        .get(serde_yaml::Value::String("row_security".to_string()))
                        .and_then(|x| x.as_mapping());
                    serde_json::json!({
                        "name": y_str(r, "name").unwrap_or(""),
                        "description": y_str(r, "description"),
                        "row_security": rs.map(|s| serde_json::json!({
                            "dimension": y_str(s, "dimension").unwrap_or(""),
                            "predicate": y_str(s, "predicate").unwrap_or(""),
                        })),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(serde_json::json!({
        "cubes": [{
            "name": y_str(cube, "name").unwrap_or(""),
            "description": y_str(cube, "description"),
            "datasource": y_str(cube, "datasource").unwrap_or(""),
            "fact_table": y_str(cube, "fact_table").unwrap_or(""),
            "grain": y_str(cube, "grain").unwrap_or(""),
            "source_file": source_path,
            "measures": measures,
            "dimensions": dimensions,
            "roles": roles,
        }],
        "notes": [],
    }))
}

/// Read a schema file and return its cube graph (local YAML parse).
///
/// XML input is not yet projected to a graph: Mondrian element scanning
/// belongs with the P2 element-parity work, so XML files return an empty
/// cube list with an explanatory note rather than a half-correct graph.
#[tauri::command]
pub fn get_cube_graph(path: String) -> Result<serde_json::Value, String> {
    let root = workspace_root();
    let root_canon = root.canonicalize().map_err(|e| {
        cmd_err(
            "get_cube_graph",
            format!("workspace root not accessible: {e}"),
        )
    })?;
    let abs = resolve_schema_path(&root, &path, "get_cube_graph")?;
    let kind =
        SchemaKind::detect(&abs).ok_or_else(|| format!("unsupported schema extension: {path}"))?;
    let content = std::fs::read_to_string(&abs)
        .map_err(|e| cmd_err("get_cube_graph", format!("cannot read {path}: {e}")))?;
    let rel = display_path(&root_canon, &abs);
    if kind == SchemaKind::Xml {
        return Ok(serde_json::json!({
            "cubes": [],
            "notes": [{
                "severity": "info",
                "message": "XML schemas are not yet projected to a cube graph; open the YAML model or use the Schema Editor.",
            }],
        }));
    }
    extract_cube_graph(&content, &rel, "get_cube_graph")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn tmp_root(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        dir.push(format!("rolap-schema-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schemas/examples")).unwrap();
        std::fs::create_dir_all(dir.join("shared/dimensions")).unwrap();
        dir
    }

    fn write_schema(root: &Path, rel: &str, content: &str) -> PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        p
    }

    /// Regression: the desktop is launched from `crates/rolap-desktop`, so
    /// using the bare working directory as the workspace root found no
    /// `schemas/` directory there. Schema Studio then listed nothing while the
    /// server still reported a loaded model - "shown but not selectable".
    #[test]
    fn workspace_root_walks_up_to_the_directory_holding_schemas() {
        let root = tmp_root("walk-up");
        let nested = root.join("crates/rolap-desktop");
        std::fs::create_dir_all(&nested).unwrap();

        assert_eq!(discover_workspace_root(&nested), root);
    }

    #[test]
    fn workspace_root_prefers_schemas_over_a_deeper_git_directory() {
        let root = tmp_root("walk-preference");
        std::fs::create_dir_all(root.join("nested/.git")).unwrap();
        let nested = root.join("nested/work");
        std::fs::create_dir_all(&nested).unwrap();

        // `schemas/` is the schema-specific marker and wins, even though the
        // `nested/.git` directory is closer to the start.
        assert_eq!(discover_workspace_root(&nested), root);
    }

    #[test]
    fn workspace_root_falls_back_to_the_repository_root_then_the_start() {
        let base = std::env::temp_dir().join(format!("rolap-schema-bare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let nested = repo.join("crates/desktop");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();

        // No `schemas/` anywhere, but `.git` marks the repository root.
        assert_eq!(discover_workspace_root(&nested), repo);

        // Neither marker: the start directory is the honest answer, and the
        // commands that use it report the missing root rather than guessing.
        std::fs::remove_dir_all(repo.join(".git")).unwrap();
        assert_eq!(discover_workspace_root(&nested), nested);
    }

    const GOOD_YAML: &str = r#"cube:
  name: Sales
  datasource: clickhouse_prod
  fact_table: sales.fact_order_lines
  grain: "one row per order line"
  measures:
    - name: Sales Amount
      column: net_amount
      aggregation: sum
  dimensions:
    - name: Product
      table: sales.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
"#;

    #[test]
    fn traversal_rejected() {
        let root = tmp_root("traversal");
        let canon = root.canonicalize().unwrap();
        assert!(resolve_schema_path(&canon, "../../../etc/passwd", "test").is_err());
        assert!(
            resolve_schema_path(&canon, "C:/Windows/System32/drivers/etc/hosts", "test").is_err()
        );
    }

    #[test]
    fn archive_base_pinned_not_cwd() {
        let root = tmp_root("base");
        let canon = root.canonicalize().unwrap();
        let schema = write_schema(&root, "schemas/examples/a.yaml", GOOD_YAML);
        let abs = schema.canonicalize().unwrap();
        let base = archive_base_for(&abs, &canon);
        assert_eq!(base, canon.join(ARCHIVE_DIR_NAME));
    }

    #[test]
    fn l1_yaml_bad_and_l2_missing_grain() {
        let r = validate_local_report("x.yaml", "cube: [unclosed", "");
        assert_eq!(r["ok"], false);
        assert_eq!(r["checks"][0]["level"], "L1");
        assert_eq!(r["checks"][0]["passed"], false);

        let no_grain = GOOD_YAML.replace("  grain: \"one row per order line\"\n", "");
        let r2 = validate_local_report("x.yaml", &no_grain, "");
        assert_eq!(r2["ok"], false);
        let l2 = &r2["checks"][1];
        assert_eq!(l2["passed"], false);
        assert!(l2["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["message"].as_str().unwrap().contains("grain")));
    }

    #[test]
    fn degenerate_dimension_passes_l2_and_many_to_many_fails() {
        let deg_yaml = r#"cube:
  name: WideOrders
  datasource: clickhouse_prod
  fact_table: sales.orders
  grain: one row per order
  measures:
    - name: Revenue
      column: amount
      aggregation: sum
  dimensions:
    - name: Channel
      hierarchies:
        - name: Channel
          levels:
            - name: Sales Channel
              column: sales_channel
"#;
        let ok = validate_local_report("wide.yaml", deg_yaml, "");
        assert_eq!(ok["ok"], true, "degenerate dim must pass L2: {ok}");

        let m2m_yaml = r#"cube:
  name: BadRel
  datasource: clickhouse_prod
  fact_table: sales.orders
  grain: one row per order
  measures: []
  dimensions:
    - name: Tag
      table: sales.dim_tag
      join:
        fact_column: tag_id
        dim_column: id
        relationship: many_to_many
"#;
        let bad = validate_local_report("bad_rel.yaml", m2m_yaml, "");
        assert_eq!(bad["ok"], false);
        assert!(bad["checks"][1]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["message"]
                .as_str()
                .unwrap()
                .contains("invalid relationship")));
    }

    #[test]
    fn schema_l2_enforces_rolap_semantic_rules() {
        let bad_semantic = r#"cube:
  name: BadSemantic
  datasource: clickhouse_prod
  fact_table: sales.orders
  grain: one row per order
  measures:
    - name: Revenue
      column: amount
      aggregation: sum
      offset: "last year please"
      exclude_dimensions:
        - MissingDim
      semi_additive: last_non_empty
    - name: Revenue
      column: amount
      aggregation: sum
  dimensions:
    - name: Channel
      hierarchies:
        - name: Channel
          levels:
            - name: Sales Channel
              column: sales_channel
"#;
        let report = validate_local_report("bad_sem.yaml", bad_semantic, "");
        assert_eq!(report["ok"], false);
        let msgs: Vec<&str> = report["checks"][1]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["message"].as_str())
            .collect();
        let joined = msgs.join("\n");
        assert!(joined.contains("unique-measure-names"), "{joined}");
        assert!(joined.contains("invalid-measure-offset"), "{joined}");
        assert!(joined.contains("unknown-excluded-dimension"), "{joined}");
        assert!(joined.contains("semi-additive-requires-calendar"), "{joined}");
    }

    #[test]
    fn l1_xml_bad_and_l2_missing_cube() {
        let r = validate_local_report("x.xml", "<Schema><Cube>", "");
        assert_eq!(r["ok"], false);
        let r2 = validate_local_report("x.xml", "<Schema name=\"s\"></Schema>", "");
        assert_eq!(r2["checks"][1]["passed"], false);
    }

    #[test]
    fn archive_retention_fifo() {
        let root = tmp_root("retention");
        let canon = root.canonicalize().unwrap();
        let schema = write_schema(&root, "schemas/examples/a.yaml", GOOD_YAML);
        let abs = schema.canonicalize().unwrap();
        for i in 0..(RETENTION_PER_FILE + 5) {
            let bytes = format!("{GOOD_YAML}# {i}\n").into_bytes();
            archive_current(&canon, &abs, &bytes, "test", Some(true), "passed", "test").unwrap();
        }
        let entries = list_archives(&canon, &abs);
        assert_eq!(entries.len(), RETENTION_PER_FILE);
    }

    #[test]
    fn hash_stable_and_diff_summary() {
        let h1 = content_hash(b"abc");
        let h2 = content_hash(b"abc");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
        assert_eq!(diff_summary("", "x"), "initial");
        assert_eq!(diff_summary("a\nb\n", "a\nc\n"), "+1 −1 lines");
    }

    #[test]
    fn glob_lists_yaml_and_xml() {
        let root = tmp_root("glob");
        write_schema(&root, "schemas/examples/a.yaml", GOOD_YAML);
        write_schema(
            &root,
            "schemas/examples/b.xml",
            "<Schema name=\"s\"><Cube name=\"c\"><Table name=\"t\"/></Cube></Schema>",
        );
        write_schema(&root, "shared/dimensions/g.yaml", "name: Geo\n");
        write_schema(&root, "schemas/notes.txt", "ignore me");
        let canon = root.canonicalize().unwrap();
        let files = collect_schema_files(&canon);
        assert_eq!(files.len(), 3);
    }

    /// Golden test for the star-canvas data source: the shipped example
    /// model must yield exactly the shape the Vue Flow adapter expects
    /// (1 fact + 2 dimensions, 3 measures, 2 hierarchies, 7 levels).
    const SALES_CUBE: &str = r#"cube:
  name: Sales
  description: "Order-line-level sales facts."
  datasource: clickhouse_prod
  fact_table: sales.fact_order_lines
  grain: "one row per order line"
  measures:
    - name: Sales Amount
      column: net_amount
      aggregation: sum
    - name: Order Count
      column: order_id
      aggregation: count_distinct
    - name: Average Order Value
      calculated: true
      expression: "[Measures].[Sales Amount] / [Measures].[Order Count]"
  dimensions:
    - name: Product
      table: sales.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Subcategory
              column: subcategory
            - name: Product Name
              column: name
    - name: Time
      table: sales.dim_date
      join:
        fact_column: order_date_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Calendar
          levels:
            - name: Year
              column: year
            - name: Quarter
              column: quarter
            - name: Month
              column: month
            - name: Date
              column: date
  roles:
    - name: RegionalManager
      description: "Can only see their own region's sales."
      row_security:
        dimension: Product
        predicate: "true"
"#;

    #[test]
    fn cube_graph_golden_shape() {
        let g = extract_cube_graph(SALES_CUBE, "schemas/examples/sales_cube.yaml", "test").unwrap();
        let cubes = g["cubes"].as_array().unwrap();
        assert_eq!(cubes.len(), 1, "one cube per file");
        let c = &cubes[0];
        assert_eq!(c["name"], "Sales");
        assert_eq!(c["fact_table"], "sales.fact_order_lines");
        assert_eq!(c["grain"], "one row per order line");

        let measures = c["measures"].as_array().unwrap();
        assert_eq!(measures.len(), 3);
        assert_eq!(measures[0]["aggregation"], "sum");
        assert_eq!(measures[1]["aggregation"], "count_distinct");
        // Calculated measure: no column, expression surfaced, marked calculated.
        assert_eq!(measures[2]["aggregation"], "calculated");
        assert!(measures[2]["column"].is_null());
        assert_eq!(
            measures[2]["expression"],
            "[Measures].[Sales Amount] / [Measures].[Order Count]"
        );

        let dims = c["dimensions"].as_array().unwrap();
        assert_eq!(dims.len(), 2);
        assert_eq!(dims[0]["table"], "sales.dim_product");
        assert_eq!(dims[0]["join"]["fact_column"], "product_id");
        assert_eq!(dims[0]["join"]["dim_column"], "id");
        assert_eq!(dims[0]["join"]["relationship"], "many_to_one");
        assert_eq!(dims[0]["hierarchies"].as_array().unwrap().len(), 1);

        let total_levels: usize = dims
            .iter()
            .map(|d| {
                d["hierarchies"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| h["levels"].as_array().unwrap().len())
                    .sum::<usize>()
            })
            .sum();
        assert_eq!(total_levels, 7, "3 product levels + 4 calendar levels");

        let roles = c["roles"].as_array().unwrap();
        assert_eq!(roles.len(), 1);
        assert_eq!(roles[0]["name"], "RegionalManager");
        assert_eq!(roles[0]["row_security"]["dimension"], "Product");
    }

    #[test]
    fn cube_graph_rejects_malformed_yaml() {
        assert!(extract_cube_graph("cube: [unclosed", "x.yaml", "test").is_err());
        assert!(extract_cube_graph("not_a_cube: true", "x.yaml", "test").is_err());
    }

    #[test]
    fn cube_graph_handles_ref_dimension_without_table() {
        let src = r#"cube:
  name: C
  fact_table: db.f
  grain: g
  measures: []
  dimensions:
    - ref: shared/dimensions/geo.yaml
      join:
        fact_column: region_id
        dim_column: id
        relationship: many_to_one
"#;
        let g = extract_cube_graph(src, "x.yaml", "test").unwrap();
        let d = &g["cubes"][0]["dimensions"][0];
        assert_eq!(d["ref"], "shared/dimensions/geo.yaml");
        assert!(d["table"].is_null(), "conformed dims carry no local table");
        assert_eq!(d["join"]["fact_column"], "region_id");
    }
}

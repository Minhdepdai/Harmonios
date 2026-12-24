//! AOT and static optimization tooling for HarmoniosLite standalone app packages.
//!
//! Pure `std`, zero-dependency implementation providing:
//! 1. [`StubPatchRule`] & [`GotPatchPlan`] (`got_patches.json`) for direct GOT/stub
//!    patching of hot Darwin symbols to `liblite_runtime.a` C-ABI (`hm_lite_*`) functions.
//! 2. [`MetallibInventory`] (`shader_prewarm.json`) for recursive `*.metallib` discovery
//!    and deterministic FNV-1a/length fingerprinting for `lite-gpu::PipelineCacheStore`.
//! 3. [`HotClusterProfile`] (`HMLHC001` compact binary format, `hot_clusters_<bundleId>.bin`)
//!    for `lite-pager` startup pre-faulting.

use std::fs;
use std::path::{Path, PathBuf};

use crate::ipa::validate_bundle_id;

/// Output filename for GOT/stub patch plans.
pub const GOT_PATCHES_FILE: &str = "got_patches.json";
/// Output filename for Metal shader prewarm inventory manifests.
pub const SHADER_PREWARM_FILE: &str = "shader_prewarm.json";
/// Current JSON schema version for AOT optimization manifests.
pub const AOT_SCHEMA_VERSION: u32 = 1;

/// 8-byte magic header for `HotClusterProfile` binary files.
pub const HOT_CLUSTER_MAGIC: &[u8; 8] = b"HMLHC001";
/// Binary format version for `HMLHC001`.
pub const HOT_CLUSTER_VERSION: u16 = 1;
/// Header size in bytes: magic(8) + version(2) + flags(2) + record_count(4) + checksum(8).
pub const HOT_CLUSTER_HEADER_LEN: usize = 24;
/// Record size in bytes: mapping_idx(4) + start_page(4) + page_count(2).
pub const HOT_CLUSTER_RECORD_LEN: usize = 10;

const FNV1A_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_64_PRIME: u64 = 0x0100_0000_01b3;

/// Computes a deterministic 64-bit FNV-1a hash over `bytes`.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV1A_64_OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_64_PRIME);
    }
    hash
}

/// Maps a single hot Darwin/Apple symbol to a direct `liblite_runtime.a` C-ABI symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StubPatchRule {
    pub darwin_symbol: String,
    pub runtime_symbol: String,
    pub category: String,
    pub eliminates_trap: bool,
}

impl StubPatchRule {
    /// Creates a new stub/GOT patch rule.
    pub fn new(
        darwin_symbol: impl Into<String>,
        runtime_symbol: impl Into<String>,
        category: impl Into<String>,
        eliminates_trap: bool,
    ) -> Self {
        Self {
            darwin_symbol: darwin_symbol.into(),
            runtime_symbol: runtime_symbol.into(),
            category: category.into(),
            eliminates_trap,
        }
    }
}

/// AOT GOT/stub patch plan (`got_patches.json`) eliminating runtime `SIGILL`/`SIGSEGV`
/// trap overhead for hot Darwin symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GotPatchPlan {
    pub schema_version: u32,
    pub bundle_id: String,
    pub target_runtime: String,
    pub rules: Vec<StubPatchRule>,
}

/// Default hot Darwin -> `hm_lite_*` symbol mappings.
const DEFAULT_HOT_SYMBOL_MAPPINGS: [(&str, &str, &str); 11] = [
    ("_os_unfair_lock_lock", "hm_lite_os_unfair_lock_lock", "sync"),
    ("_os_unfair_lock_unlock", "hm_lite_os_unfair_lock_unlock", "sync"),
    ("__ulock_wait", "hm_lite_ulock_wait", "sync"),
    ("__ulock_wake", "hm_lite_ulock_wake", "sync"),
    ("_kqueue", "hm_lite_kqueue", "event"),
    ("_kevent64", "hm_lite_kevent64", "event"),
    ("_CFPreferencesCopyAppValue", "hm_lite_prefs_get", "prefs"),
    ("_CFPreferencesSetAppValue", "hm_lite_prefs_set", "prefs"),
    ("_SecItemCopyMatching", "hm_lite_keychain_get", "keychain"),
    ("_SecItemAdd", "hm_lite_keychain_set", "keychain"),
    (
        "_MTLCreateSystemDefaultDevice",
        "hm_lite_mtl_create_system_default_device",
        "metal",
    ),
];

impl GotPatchPlan {
    /// Builds the default GOT/stub patch plan for `bundle_id` targeting `liblite_runtime.a`.
    pub fn default_for_bundle(bundle_id: impl Into<String>) -> Self {
        let rules = DEFAULT_HOT_SYMBOL_MAPPINGS
            .iter()
            .map(|(darwin, runtime, category)| {
                StubPatchRule::new(*darwin, *runtime, *category, true)
            })
            .collect();
        Self {
            schema_version: AOT_SCHEMA_VERSION,
            bundle_id: bundle_id.into(),
            target_runtime: "liblite_runtime.a".to_string(),
            rules,
        }
    }

    /// Inserts or replaces a patch rule keyed by `darwin_symbol`.
    pub fn upsert_rule(&mut self, rule: StubPatchRule) {
        if let Some(existing) = self
            .rules
            .iter_mut()
            .find(|r| r.darwin_symbol == rule.darwin_symbol)
        {
            *existing = rule;
        } else {
            self.rules.push(rule);
        }
    }

    /// Looks up a rule by Darwin symbol name.
    pub fn lookup(&self, darwin_symbol: &str) -> Option<&StubPatchRule> {
        self.rules.iter().find(|r| r.darwin_symbol == darwin_symbol)
    }

    /// Serializes the patch plan to pretty-printed JSON.
    pub fn to_json(&self) -> String {
        let mut rules_json = String::new();
        for (idx, rule) in self.rules.iter().enumerate() {
            if idx > 0 {
                rules_json.push_str(",\n");
            }
            rules_json.push_str(&format!(
                "    {{\n      \"darwinSymbol\": \"{}\",\n      \"runtimeSymbol\": \"{}\",\n      \"category\": \"{}\",\n      \"eliminatesTrap\": {}\n    }}",
                json_escape(&rule.darwin_symbol),
                json_escape(&rule.runtime_symbol),
                json_escape(&rule.category),
                rule.eliminates_trap
            ));
        }
        format!(
            "{{\n  \"schemaVersion\": {},\n  \"bundleId\": \"{}\",\n  \"targetRuntime\": \"{}\",\n  \"rules\": [\n{}\n  ]\n}}\n",
            self.schema_version,
            json_escape(&self.bundle_id),
            json_escape(&self.target_runtime),
            rules_json
        )
    }

    /// Parses a `got_patches.json` document.
    pub fn from_json(input: &str) -> Result<Self, String> {
        let schema_version = extract_json_u32(input, "schemaVersion")
            .ok_or_else(|| "missing or invalid 'schemaVersion'".to_string())?;
        let bundle_id = extract_json_string(input, "bundleId")
            .ok_or_else(|| "missing or invalid 'bundleId'".to_string())?;
        let target_runtime = extract_json_string(input, "targetRuntime")
            .ok_or_else(|| "missing or invalid 'targetRuntime'".to_string())?;

        let array_body = extract_json_array_body(input, "rules")?;
        let mut rules = Vec::new();
        for obj_body in split_json_objects(array_body)? {
            let darwin_symbol = extract_json_string(obj_body, "darwinSymbol")
                .ok_or_else(|| "rules entry missing 'darwinSymbol'".to_string())?;
            let runtime_symbol = extract_json_string(obj_body, "runtimeSymbol")
                .ok_or_else(|| "rules entry missing 'runtimeSymbol'".to_string())?;
            let category = extract_json_string(obj_body, "category")
                .ok_or_else(|| "rules entry missing 'category'".to_string())?;
            let eliminates_trap = extract_json_bool(obj_body, "eliminatesTrap")
                .ok_or_else(|| "rules entry missing or invalid 'eliminatesTrap'".to_string())?;
            rules.push(StubPatchRule {
                darwin_symbol,
                runtime_symbol,
                category,
                eliminates_trap,
            });
        }

        Ok(Self {
            schema_version,
            bundle_id,
            target_runtime,
            rules,
        })
    }

    /// Writes `got_patches.json` to `path`.
    pub fn write_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create parent dir {}: {e}", parent.display())
                })?;
            }
        }
        fs::write(path, self.to_json())
            .map_err(|e| format!("failed to write {}: {e}", path.display()))
    }

    /// Reads and parses `got_patches.json` from `path`.
    pub fn read_from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        Self::from_json(&raw)
    }
}

/// Single `*.metallib` entry in [`MetallibInventory`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetallibEntry {
    pub relative_path: String,
    pub size_bytes: u64,
    pub fnv1a_64: u64,
    pub fingerprint: String,
}

/// Recursive inventory of `*.metallib` shader libraries in an app bundle (`shader_prewarm.json`)
/// used by `lite-gpu::PipelineCacheStore`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetallibInventory {
    pub schema_version: u32,
    pub bundle_id: String,
    pub entries: Vec<MetallibEntry>,
    pub total_bytes: u64,
    pub inventory_hash: u64,
}

impl MetallibInventory {
    /// Recursively scans `app_dir` for `*.metallib` files and computes deterministic
    /// FNV-1a + length fingerprints.
    pub fn scan(app_dir: &Path, bundle_id: impl Into<String>) -> Result<Self, String> {
        if !app_dir.is_dir() {
            return Err(format!(
                "app directory does not exist or is not a directory: {}",
                app_dir.display()
            ));
        }

        let mut metallib_paths = Vec::new();
        collect_metallibs_recursive(app_dir, &mut metallib_paths)?;

        let mut entries = Vec::with_capacity(metallib_paths.len());
        for full_path in metallib_paths {
            let rel = full_path
                .strip_prefix(app_dir)
                .map_err(|e| format!("failed to strip prefix {}: {e}", app_dir.display()))?;
            let relative_path = normalize_rel_path(rel);
            let bytes = fs::read(&full_path)
                .map_err(|e| format!("failed to read {}: {e}", full_path.display()))?;
            let size_bytes = bytes.len() as u64;
            let hash = fnv1a_64(&bytes);
            let fingerprint = format!("{hash:016x}:{size_bytes}");
            entries.push(MetallibEntry {
                relative_path,
                size_bytes,
                fnv1a_64: hash,
                fingerprint,
            });
        }

        // Sort lexicographically by normalized relative path for cross-platform determinism.
        entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        let total_bytes = entries.iter().map(|e| e.size_bytes).sum();
        let inventory_hash = compute_inventory_hash(&entries);

        Ok(Self {
            schema_version: AOT_SCHEMA_VERSION,
            bundle_id: bundle_id.into(),
            entries,
            total_bytes,
            inventory_hash,
        })
    }

    /// Serializes the inventory to `shader_prewarm.json` format.
    pub fn to_json(&self) -> String {
        let mut items = String::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            if idx > 0 {
                items.push_str(",\n");
            }
            items.push_str(&format!(
                "    {{\n      \"relativePath\": \"{}\",\n      \"sizeBytes\": {},\n      \"fnv1a64\": \"{:016x}\",\n      \"fingerprint\": \"{}\"\n    }}",
                json_escape(&entry.relative_path),
                entry.size_bytes,
                entry.fnv1a_64,
                json_escape(&entry.fingerprint)
            ));
        }
        format!(
            "{{\n  \"schemaVersion\": {},\n  \"bundleId\": \"{}\",\n  \"totalBytes\": {},\n  \"inventoryHash\": \"{:016x}\",\n  \"metallibs\": [\n{}\n  ]\n}}\n",
            self.schema_version,
            json_escape(&self.bundle_id),
            self.total_bytes,
            self.inventory_hash,
            items
        )
    }

    /// Parses a `shader_prewarm.json` document.
    pub fn from_json(input: &str) -> Result<Self, String> {
        let schema_version = extract_json_u32(input, "schemaVersion")
            .ok_or_else(|| "missing or invalid 'schemaVersion'".to_string())?;
        let bundle_id = extract_json_string(input, "bundleId")
            .ok_or_else(|| "missing or invalid 'bundleId'".to_string())?;
        let total_bytes = extract_json_u64(input, "totalBytes")
            .ok_or_else(|| "missing or invalid 'totalBytes'".to_string())?;
        let inventory_hash_hex = extract_json_string(input, "inventoryHash")
            .ok_or_else(|| "missing or invalid 'inventoryHash'".to_string())?;
        let inventory_hash = u64::from_str_radix(&inventory_hash_hex, 16)
            .map_err(|_| format!("invalid hex 'inventoryHash': {inventory_hash_hex}"))?;

        let array_body = extract_json_array_body(input, "metallibs")?;
        let mut entries = Vec::new();
        for obj_body in split_json_objects(array_body)? {
            let relative_path = extract_json_string(obj_body, "relativePath")
                .ok_or_else(|| "metallibs entry missing 'relativePath'".to_string())?;
            let size_bytes = extract_json_u64(obj_body, "sizeBytes")
                .ok_or_else(|| "metallibs entry missing 'sizeBytes'".to_string())?;
            let fnv_hex = extract_json_string(obj_body, "fnv1a64")
                .ok_or_else(|| "metallibs entry missing 'fnv1a64'".to_string())?;
            let fnv1a_64 = u64::from_str_radix(&fnv_hex, 16)
                .map_err(|_| format!("invalid hex 'fnv1a64': {fnv_hex}"))?;
            let fingerprint = extract_json_string(obj_body, "fingerprint")
                .ok_or_else(|| "metallibs entry missing 'fingerprint'".to_string())?;
            entries.push(MetallibEntry {
                relative_path,
                size_bytes,
                fnv1a_64,
                fingerprint,
            });
        }

        Ok(Self {
            schema_version,
            bundle_id,
            entries,
            total_bytes,
            inventory_hash,
        })
    }

    /// Writes `shader_prewarm.json` to `path`.
    pub fn write_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create parent dir {}: {e}", parent.display())
                })?;
            }
        }
        fs::write(path, self.to_json())
            .map_err(|e| format!("failed to write {}: {e}", path.display()))
    }
}

fn collect_metallibs_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("failed to read directory {}: {e}", dir.display()))?;
    for entry_res in entries {
        let entry = entry_res
            .map_err(|e| format!("failed to read entry in {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_metallibs_recursive(&path, out)?;
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("metallib"))
        {
            out.push(path);
        }
    }
    Ok(())
}

fn normalize_rel_path(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn compute_inventory_hash(entries: &[MetallibEntry]) -> u64 {
    let mut hash = FNV1A_64_OFFSET_BASIS;
    for entry in entries {
        for &b in entry.relative_path.as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV1A_64_PRIME);
        }
        hash ^= u64::from(b'\0');
        hash = hash.wrapping_mul(FNV1A_64_PRIME);
        for &b in entry.fingerprint.as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV1A_64_PRIME);
        }
        hash ^= u64::from(b'\n');
        hash = hash.wrapping_mul(FNV1A_64_PRIME);
    }
    hash
}

/// Single contiguous page-cluster record for `lite-pager` startup pre-faulting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct HotClusterRecord {
    pub mapping_idx: u32,
    pub start_page: u32,
    pub page_count: u16,
}

impl HotClusterRecord {
    /// Creates a new hot cluster record.
    pub const fn new(mapping_idx: u32, start_page: u32, page_count: u16) -> Self {
        Self {
            mapping_idx,
            start_page,
            page_count,
        }
    }
}

/// Compact `HMLHC001` binary profile (`hot_clusters_<bundleId>.bin`) of sorted
/// `(mapping_idx: u32, start_page: u32, page_count: u16)` records for `lite-pager`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotClusterProfile {
    pub records: Vec<HotClusterRecord>,
}

impl HotClusterProfile {
    /// Constructs a [`HotClusterProfile`], sorting records canonically by
    /// `(mapping_idx, start_page, page_count)`.
    pub fn new(mut records: Vec<HotClusterRecord>) -> Self {
        records.sort();
        Self { records }
    }

    /// Returns the canonical filename `hot_clusters_<bundleId>.bin`.
    pub fn filename_for_bundle(bundle_id: &str) -> String {
        format!("hot_clusters_{bundle_id}.bin")
    }

    /// Encodes the profile into the `HMLHC001` compact binary format.
    pub fn encode(&self) -> Vec<u8> {
        let mut sorted = self.records.clone();
        sorted.sort();

        let payload_len = sorted.len() * HOT_CLUSTER_RECORD_LEN;
        let mut payload = Vec::with_capacity(payload_len);
        for rec in &sorted {
            payload.extend_from_slice(&rec.mapping_idx.to_le_bytes());
            payload.extend_from_slice(&rec.start_page.to_le_bytes());
            payload.extend_from_slice(&rec.page_count.to_le_bytes());
        }

        let checksum = fnv1a_64(&payload);
        let mut out = Vec::with_capacity(HOT_CLUSTER_HEADER_LEN + payload.len());
        out.extend_from_slice(HOT_CLUSTER_MAGIC);
        out.extend_from_slice(&HOT_CLUSTER_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    /// Decodes and validates an `HMLHC001` binary buffer.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HOT_CLUSTER_HEADER_LEN {
            return Err(format!(
                "truncated HMLHC001 header: expected at least {HOT_CLUSTER_HEADER_LEN} bytes, got {}",
                bytes.len()
            ));
        }

        if &bytes[0..8] != HOT_CLUSTER_MAGIC {
            return Err("invalid HMLHC001 magic header".to_string());
        }

        let version = u16::from_le_bytes([bytes[8], bytes[9]]);
        if version != HOT_CLUSTER_VERSION {
            return Err(format!(
                "unsupported HMLHC001 version {version} (expected {HOT_CLUSTER_VERSION})"
            ));
        }

        let _flags = u16::from_le_bytes([bytes[10], bytes[11]]);
        let record_count = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        let expected_checksum = u64::from_le_bytes([
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]);

        let payload = &bytes[HOT_CLUSTER_HEADER_LEN..];
        let expected_payload_len = record_count
            .checked_mul(HOT_CLUSTER_RECORD_LEN)
            .ok_or_else(|| "HMLHC001 record_count overflow".to_string())?;
        if payload.len() != expected_payload_len {
            return Err(format!(
                "HMLHC001 payload length mismatch: expected {expected_payload_len} bytes, got {}",
                payload.len()
            ));
        }

        let actual_checksum = fnv1a_64(payload);
        if actual_checksum != expected_checksum {
            return Err(format!(
                "HMLHC001 checksum mismatch: expected {expected_checksum:#018x}, got {actual_checksum:#018x}"
            ));
        }

        let mut records = Vec::with_capacity(record_count);
        for chunk in payload.chunks_exact(HOT_CLUSTER_RECORD_LEN) {
            let mapping_idx = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let start_page = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let page_count = u16::from_le_bytes([chunk[8], chunk[9]]);
            let rec = HotClusterRecord {
                mapping_idx,
                start_page,
                page_count,
            };
            if let Some(prev) = records.last() {
                if rec < *prev {
                    return Err("HMLHC001 records are not sorted".to_string());
                }
            }
            records.push(rec);
        }

        Ok(Self { records })
    }

    /// Writes `hot_clusters_<bundleId>.bin` into `out_dir`.
    pub fn write_to_dir(&self, out_dir: &Path, bundle_id: &str) -> Result<PathBuf, String> {
        validate_bundle_id(bundle_id)?;
        fs::create_dir_all(out_dir)
            .map_err(|e| format!("failed to create output dir {}: {e}", out_dir.display()))?;
        let path = out_dir.join(Self::filename_for_bundle(bundle_id));
        fs::write(&path, self.encode())
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        Ok(path)
    }

    /// Reads and validates an `HMLHC001` file from `path`.
    pub fn read_from_file(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        Self::decode(&bytes)
    }
}

/// Summary of `lite-pack inspect-opt` execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectOptReport {
    pub bundle_id: String,
    pub got_patches_path: PathBuf,
    pub got_rule_count: usize,
    pub shader_prewarm_path: PathBuf,
    pub metallib_count: usize,
    pub metallib_total_bytes: u64,
    pub hot_clusters_path: PathBuf,
    pub hot_cluster_count: usize,
}

/// Generates/verifies AOT optimization artifacts (`got_patches.json`,
/// `shader_prewarm.json`, and `hot_clusters_<bundleId>.bin`) for an app bundle.
pub fn inspect_opt(
    app_dir: &Path,
    bundle_id: &str,
    out_dir: Option<&Path>,
) -> Result<InspectOptReport, String> {
    validate_bundle_id(bundle_id)?;
    let target_out = out_dir.unwrap_or(app_dir);

    let got_plan = GotPatchPlan::default_for_bundle(bundle_id);
    let got_patches_path = target_out.join(GOT_PATCHES_FILE);
    got_plan.write_to_file(&got_patches_path)?;

    let inventory = MetallibInventory::scan(app_dir, bundle_id)?;
    let shader_prewarm_path = target_out.join(SHADER_PREWARM_FILE);
    inventory.write_to_file(&shader_prewarm_path)?;

    let hot_clusters_path = target_out.join(HotClusterProfile::filename_for_bundle(bundle_id));
    let profile = if hot_clusters_path.is_file() {
        HotClusterProfile::read_from_file(&hot_clusters_path)?
    } else {
        let empty = HotClusterProfile::new(Vec::new());
        empty.write_to_dir(target_out, bundle_id)?;
        empty
    };

    Ok(InspectOptReport {
        bundle_id: bundle_id.to_string(),
        got_patches_path,
        got_rule_count: got_plan.rules.len(),
        shader_prewarm_path,
        metallib_count: inventory.entries.len(),
        metallib_total_bytes: inventory.total_bytes,
        hot_clusters_path,
        hot_cluster_count: profile.records.len(),
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn find_key_value_start<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0;
    while let Some(pos) = json[search_from..].find(&needle) {
        let after_key = &json[search_from + pos + needle.len()..];
        let trimmed = after_key.trim_start();
        if let Some(rest) = trimmed.strip_prefix(':') {
            return Some(rest.trim_start());
        }
        search_from += pos + needle.len();
    }
    None
}

fn parse_json_string_literal(s: &str) -> Option<(String, &str)> {
    let rest = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &rest[idx + 1..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let val = find_key_value_start(json, key)?;
    parse_json_string_literal(val).map(|(s, _)| s)
}

fn extract_json_u32(json: &str, key: &str) -> Option<u32> {
    let val = find_key_value_start(json, key)?;
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn extract_json_u64(json: &str, key: &str) -> Option<u64> {
    let val = find_key_value_start(json, key)?;
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

fn extract_json_bool(json: &str, key: &str) -> Option<bool> {
    let val = find_key_value_start(json, key)?;
    if val.starts_with("true") {
        Some(true)
    } else if val.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_array_body<'a>(json: &'a str, key: &str) -> Result<&'a str, String> {
    let val = find_key_value_start(json, key)
        .ok_or_else(|| format!("missing '{key}' array"))?;
    let after_open = val
        .strip_prefix('[')
        .ok_or_else(|| format!("'{key}' must be a JSON array"))?;
    let close_idx = after_open
        .find(']')
        .ok_or_else(|| format!("unterminated '{key}' array"))?;
    Ok(&after_open[..close_idx])
}

fn split_json_objects(array_body: &str) -> Result<Vec<&str>, String> {
    let mut objs = Vec::new();
    let mut cursor = array_body;
    while let Some(obj_start) = cursor.find('{') {
        let after_brace = &cursor[obj_start + 1..];
        let obj_end = after_brace
            .find('}')
            .ok_or_else(|| "unterminated object in JSON array".to_string())?;
        objs.push(&after_brace[..obj_end]);
        cursor = &after_brace[obj_end + 1..];
    }
    Ok(objs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "lite_pack_aot_{label}_{}_{}",
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn got_patch_plan_contains_all_hot_symbols_and_roundtrips() {
        let plan = GotPatchPlan::default_for_bundle("com.example.game");
        let expected_darwin = [
            "_os_unfair_lock_lock",
            "_os_unfair_lock_unlock",
            "__ulock_wait",
            "__ulock_wake",
            "_kqueue",
            "_kevent64",
            "_CFPreferencesCopyAppValue",
            "_CFPreferencesSetAppValue",
            "_SecItemCopyMatching",
            "_SecItemAdd",
            "_MTLCreateSystemDefaultDevice",
        ];

        for sym in expected_darwin {
            let rule = plan
                .lookup(sym)
                .unwrap_or_else(|| panic!("missing rule for {sym}"));
            assert!(
                rule.runtime_symbol.starts_with("hm_lite_"),
                "runtime symbol {} must start with hm_lite_",
                rule.runtime_symbol
            );
            assert!(rule.eliminates_trap);
        }

        let dir = unique_temp_dir("got_patches");
        let path = dir.join(GOT_PATCHES_FILE);
        plan.write_to_file(&path).expect("write got_patches.json");
        let loaded = GotPatchPlan::read_from_file(&path).expect("read got_patches.json");
        assert_eq!(loaded, plan);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn got_patch_plan_upsert_replaces_existing_and_appends_new() {
        let mut plan = GotPatchPlan::default_for_bundle("com.example.app");
        let initial_len = plan.rules.len();
        plan.upsert_rule(StubPatchRule::new(
            "_kqueue",
            "hm_lite_kqueue_fast",
            "event",
            true,
        ));
        assert_eq!(plan.rules.len(), initial_len);
        assert_eq!(
            plan.lookup("_kqueue").unwrap().runtime_symbol,
            "hm_lite_kqueue_fast"
        );

        plan.upsert_rule(StubPatchRule::new(
            "_mach_absolute_time",
            "hm_lite_mach_absolute_time",
            "time",
            true,
        ));
        assert_eq!(plan.rules.len(), initial_len + 1);
    }

    #[test]
    fn metallib_inventory_scans_recursively_with_deterministic_fingerprints() {
        let dir = unique_temp_dir("metallib_scan");
        let nested = dir.join("Shaders").join("Sub");
        fs::create_dir_all(&nested).expect("create nested dir");

        let lib_a = dir.join("default.metallib");
        let lib_b = nested.join("extra.METALLIB");
        let ignored = nested.join("readme.txt");

        let bytes_a = b"MTLB\x01\x00\x00\x00shader_a";
        let bytes_b = b"MTLB\x01\x00\x00\x00shader_b_longer";
        fs::write(&lib_a, bytes_a).expect("write default.metallib");
        fs::write(&lib_b, bytes_b).expect("write extra.METALLIB");
        fs::write(&ignored, b"ignore me").expect("write readme.txt");

        let inv1 = MetallibInventory::scan(&dir, "com.example.shaderapp").expect("scan 1");
        let inv2 = MetallibInventory::scan(&dir, "com.example.shaderapp").expect("scan 2");
        assert_eq!(inv1, inv2);
        assert_eq!(inv1.entries.len(), 2);
        assert_eq!(inv1.entries[0].relative_path, "Shaders/Sub/extra.METALLIB");
        assert_eq!(inv1.entries[1].relative_path, "default.metallib");
        assert_eq!(
            inv1.total_bytes,
            (bytes_a.len() + bytes_b.len()) as u64
        );
        assert_eq!(inv1.entries[1].fnv1a_64, fnv1a_64(bytes_a));
        assert_eq!(
            inv1.entries[1].fingerprint,
            format!("{:016x}:{}", fnv1a_64(bytes_a), bytes_a.len())
        );

        let manifest_path = dir.join(SHADER_PREWARM_FILE);
        inv1.write_to_file(&manifest_path)
            .expect("write shader_prewarm.json");
        let raw = fs::read_to_string(&manifest_path).expect("read shader_prewarm.json");
        let parsed = MetallibInventory::from_json(&raw).expect("parse shader_prewarm.json");
        assert_eq!(parsed, inv1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hot_cluster_profile_encodes_sorts_and_validates_hmlhc001() {
        let unsorted = vec![
            HotClusterRecord::new(2, 10, 4),
            HotClusterRecord::new(0, 32, 8),
            HotClusterRecord::new(0, 4, 2),
        ];
        let profile = HotClusterProfile::new(unsorted);
        assert_eq!(
            profile.records,
            vec![
                HotClusterRecord::new(0, 4, 2),
                HotClusterRecord::new(0, 32, 8),
                HotClusterRecord::new(2, 10, 4),
            ]
        );

        let encoded = profile.encode();
        assert_eq!(&encoded[0..8], b"HMLHC001");
        assert_eq!(
            encoded.len(),
            HOT_CLUSTER_HEADER_LEN + 3 * HOT_CLUSTER_RECORD_LEN
        );

        let decoded = HotClusterProfile::decode(&encoded).expect("decode HMLHC001");
        assert_eq!(decoded, profile);

        // Corrupt checksum / payload -> error
        let mut corrupted = encoded.clone();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0xFF;
        assert!(HotClusterProfile::decode(&corrupted).is_err());

        // Corrupt magic -> error
        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        assert!(HotClusterProfile::decode(&bad_magic).is_err());

        // Write & read file by bundle id
        let dir = unique_temp_dir("hot_clusters");
        let written = profile
            .write_to_dir(&dir, "com.example.pager")
            .expect("write hot_clusters");
        assert_eq!(
            written.file_name().and_then(|n| n.to_str()),
            Some("hot_clusters_com.example.pager.bin")
        );
        let reread = HotClusterProfile::read_from_file(&written).expect("read hot_clusters");
        assert_eq!(reread, profile);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hot_cluster_decode_rejects_unsorted_records() {
        let r1 = HotClusterRecord::new(1, 0, 1);
        let r2 = HotClusterRecord::new(0, 0, 1);
        let mut payload = Vec::new();
        for rec in [r1, r2] {
            payload.extend_from_slice(&rec.mapping_idx.to_le_bytes());
            payload.extend_from_slice(&rec.start_page.to_le_bytes());
            payload.extend_from_slice(&rec.page_count.to_le_bytes());
        }
        let checksum = fnv1a_64(&payload);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(HOT_CLUSTER_MAGIC);
        bytes.extend_from_slice(&HOT_CLUSTER_VERSION.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&checksum.to_le_bytes());
        bytes.extend_from_slice(&payload);

        let err = HotClusterProfile::decode(&bytes).expect_err("must reject unsorted records");
        assert!(err.contains("sorted"));
    }

    #[test]
    fn inspect_opt_generates_all_artifacts_and_preserves_existing_hot_clusters() {
        let dir = unique_temp_dir("inspect_opt");
        fs::create_dir_all(&dir).expect("create app dir");
        fs::write(dir.join("main.metallib"), b"MTLB_TEST").expect("write metallib");

        // Pre-seed a hot cluster profile to verify inspect_opt reads & validates it.
        let seeded = HotClusterProfile::new(vec![HotClusterRecord::new(0, 1, 16)]);
        seeded
            .write_to_dir(&dir, "com.example.opt")
            .expect("seed hot_clusters");

        let report = inspect_opt(&dir, "com.example.opt", None).expect("inspect_opt");
        assert_eq!(report.got_rule_count, 11);
        assert_eq!(report.metallib_count, 1);
        assert_eq!(report.metallib_total_bytes, 9);
        assert_eq!(report.hot_cluster_count, 1);
        assert!(report.got_patches_path.is_file());
        assert!(report.shader_prewarm_path.is_file());
        assert!(report.hot_clusters_path.is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}

//! `re.headers`: executable headers for PE, ELF and Mach-O (including
//! universal binaries), parsed read-only with the `object` crate.

mod pe;

use crate::common::{
    assessment, blocking, describe, entropy, hex, output, path_schema, round3, str_arg,
};
use crate::guard::Guard;
use aai_tools::{CallAssessment, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use object::read::macho::{FatArch, MachOFatFile};
use object::{FileKind, NameOrOrdinal, Object, ObjectSection};
use serde_json::{Map, Value, json};

const MAX_SECTIONS: usize = 96;
const MAX_IMPORTS: usize = 800;
const MAX_EXPORTS: usize = 600;
const MAX_NAME: usize = 160;

fn name_text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    if s.chars().count() > MAX_NAME {
        let mut cut: String = s.chars().take(MAX_NAME).collect();
        cut.push('…');
        cut
    } else {
        s.into_owned()
    }
}

fn parse_error(what: &str, e: object::Error) -> ToolError {
    ToolError::Execution(format!("malformed {what}: {e}"))
}

/// Header report for an executable or object file.
pub(crate) fn analyse(data: &[u8]) -> Result<Value, ToolError> {
    let kind = FileKind::parse(data).map_err(|e| {
        ToolError::Execution(format!(
            "not a PE, ELF or Mach-O file ({e}); use re.identify to see what it is"
        ))
    })?;
    match kind {
        FileKind::MachOFat32 => fat(MachOFatFile::<object::macho::FatArch32>::parse(data)),
        FileKind::MachOFat64 => fat(MachOFatFile::<object::macho::FatArch64>::parse(data)),
        FileKind::Pe32
        | FileKind::Pe64
        | FileKind::Elf32
        | FileKind::Elf64
        | FileKind::MachO32
        | FileKind::MachO64 => image(data, kind),
        other => Err(ToolError::Execution(format!(
            "{other:?} files are not supported by re.headers; use re.identify, re.strings or re.hexdump"
        ))),
    }
}

fn fat<A: FatArch>(parsed: object::Result<MachOFatFile<'_, A>>) -> Result<Value, ToolError> {
    let fat = parsed.map_err(|e| parse_error("Mach-O universal binary", e))?;
    let arches: Vec<Value> = fat
        .arches()
        .iter()
        .take(MAX_SECTIONS)
        .map(|a| {
            let (offset, size) = a.file_range();
            json!({"architecture": format!("{:?}", a.architecture()), "offset": offset, "size": size})
        })
        .collect();
    Ok(json!({
        "format": "Mach-O universal (fat) binary",
        "architectures": arches,
        "note": "each architecture is a complete Mach-O image at the given offset",
    }))
}

fn image(data: &[u8], kind: FileKind) -> Result<Value, ToolError> {
    let file = object::File::parse(data).map_err(|e| parse_error("executable", e))?;
    let mut anomalies = Vec::new();
    let mut report = Map::new();
    report.insert("format".into(), json!(format!("{:?}", file.format())));
    report.insert(
        "architecture".into(),
        json!(format!("{:?}", file.architecture())),
    );
    report.insert("is_64".into(), json!(file.is_64()));
    report.insert("little_endian".into(), json!(file.is_little_endian()));
    report.insert("kind".into(), json!(format!("{:?}", file.kind())));
    report.insert("entry".into(), json!(format!("0x{:x}", file.entry())));
    report.insert("has_debug_symbols".into(), json!(file.has_debug_symbols()));

    match kind {
        FileKind::Pe32 => {
            report.insert(
                "pe".into(),
                pe::details::<object::pe::ImageNtHeaders32>(data, &mut anomalies)?,
            );
        }
        FileKind::Pe64 => {
            report.insert(
                "pe".into(),
                pe::details::<object::pe::ImageNtHeaders64>(data, &mut anomalies)?,
            );
        }
        _ => {
            report.insert("sections".into(), sections(&file, &mut anomalies));
        }
    }
    match file.pdb_info() {
        Ok(Some(cv)) => {
            report.insert("pdb_path".into(), json!(name_text(cv.path())));
        }
        Ok(None) => {}
        Err(e) => anomalies.push(format!("debug directory unreadable: {e}")),
    }
    match file.build_id() {
        Ok(Some(id)) => {
            report.insert("build_id".into(), json!(hex(id)));
        }
        Ok(None) => {}
        Err(e) => anomalies.push(format!("build id unreadable: {e}")),
    }
    match file.mach_uuid() {
        Ok(Some(uuid)) => {
            report.insert("mach_uuid".into(), json!(hex(&uuid)));
        }
        Ok(None) => {}
        Err(e) => anomalies.push(format!("Mach-O UUID unreadable: {e}")),
    }
    report.insert("imports".into(), imports(&file, &mut anomalies));
    report.insert("exports".into(), exports(&file, &mut anomalies));
    report.insert("anomalies".into(), json!(anomalies));
    Ok(Value::Object(report))
}

fn sections(file: &object::File<'_>, anomalies: &mut Vec<String>) -> Value {
    let mut out = Vec::new();
    for (i, s) in file.sections().enumerate() {
        if i >= MAX_SECTIONS {
            anomalies.push(format!(
                "more than {MAX_SECTIONS} sections; the rest are not listed"
            ));
            break;
        }
        let name = match s.name_bytes() {
            Ok(n) => name_text(n),
            Err(e) => format!("<unreadable name: {e}>"),
        };
        let (h, range) = match s.file_range() {
            Some((off, size)) => match s.data() {
                Ok(bytes) => (json!(round3(entropy(bytes))), json!([off, size])),
                Err(e) => {
                    anomalies.push(format!("section {name:?} data unreadable: {e}"));
                    (Value::Null, json!([off, size]))
                }
            },
            None => (Value::Null, Value::Null),
        };
        out.push(json!({
            "name": name, "kind": format!("{:?}", s.kind()), "address": format!("0x{:x}", s.address()),
            "size": s.size(), "file_range": range, "entropy": h,
        }));
    }
    Value::Array(out)
}

fn imports(file: &object::File<'_>, anomalies: &mut Vec<String>) -> Value {
    let iter = match file.imports() {
        Ok(it) => it,
        Err(e) => {
            anomalies.push(format!("import table unreadable: {e}"));
            return json!({});
        }
    };
    let mut by_lib: Map<String, Value> = Map::new();
    let mut total = 0usize;
    for item in iter {
        let import = match item {
            Ok(i) => i,
            Err(e) => {
                anomalies.push(format!("import table damaged: {e}"));
                break;
            }
        };
        total += 1;
        if total > MAX_IMPORTS {
            continue;
        }
        let lib = name_text(import.library());
        let lib = if lib.is_empty() {
            "(unspecified)".to_string()
        } else {
            lib
        };
        let name = match import.name() {
            NameOrOrdinal::Name(n) => name_text(n),
            NameOrOrdinal::Ordinal(o) => format!("#{o}"),
        };
        if let Value::Array(list) = by_lib.entry(lib).or_insert_with(|| json!([])) {
            list.push(json!(name));
        }
    }
    if total > MAX_IMPORTS {
        anomalies.push(format!(
            "{total} imports; only the first {MAX_IMPORTS} are listed"
        ));
    }
    Value::Object(by_lib)
}

fn exports(file: &object::File<'_>, anomalies: &mut Vec<String>) -> Value {
    let iter = match file.exports() {
        Ok(it) => it,
        Err(e) => {
            anomalies.push(format!("export table unreadable: {e}"));
            return json!([]);
        }
    };
    let mut out = Vec::new();
    let mut total = 0usize;
    for item in iter {
        let export = match item {
            Ok(x) => x,
            Err(e) => {
                anomalies.push(format!("export table damaged: {e}"));
                break;
            }
        };
        total += 1;
        if total > MAX_EXPORTS {
            continue;
        }
        out.push(json!(match export.name() {
            NameOrOrdinal::Name(n) => name_text(n),
            NameOrOrdinal::Ordinal(o) => format!("#{o}"),
        }));
    }
    if total > MAX_EXPORTS {
        anomalies.push(format!(
            "{total} exports; only the first {MAX_EXPORTS} are listed"
        ));
    }
    Value::Array(out)
}

pub(crate) struct ReHeaders {
    d: ToolDescriptor,
    guard: Guard,
}

impl ReHeaders {
    pub fn new(guard: Guard) -> Self {
        Self {
            d: describe(
                "re.headers",
                "Executable headers",
                "Parse the headers of a PE (Windows .exe/.dll/.sys), ELF or Mach-O file without running or loading it: \
                 machine, subsystem, timestamp, mitigations (ASLR, DEP, CFG), sections with entropy, imports, exports, \
                 .NET CLR header presence, debug ids, and anomalies such as writable+executable sections.",
                path_schema(json!({})),
                "a JSON report; names inside it come from the file and are untrusted",
            ),
            guard,
        }
    }
}

#[async_trait]
impl Tool for ReHeaders {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.d
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(&self.d, args))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let target = self.guard.target(ctx, str_arg(&args, "path")?).await?;
        let guard = self.guard.clone();
        blocking(move || {
            let data = guard.read_all(&target)?;
            let mut report = analyse(&data)?;
            if let Value::Object(map) = &mut report {
                map.insert("path".into(), json!(target.display));
                map.insert("size".into(), json!(data.len()));
            }
            let text = serde_json::to_string_pretty(&report)
                .map_err(|e| ToolError::Execution(format!("could not render the report: {e}")))?;
            Ok(output(text, report, false))
        })
        .await
    }
}

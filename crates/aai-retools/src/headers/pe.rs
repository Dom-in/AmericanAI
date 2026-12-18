//! PE (Windows .exe/.dll/.sys) specifics: machine, subsystem, timestamps,
//! mitigations, sections with entropy, .NET CLR header, signature presence.

use crate::common::{entropy, round3};
use aai_tools::ToolError;
use object::LittleEndian as LE;
use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, PeFile};
use serde_json::{Value, json};

/// Most sections listed; a real image has a handful, a hostile one up to 65535.
const MAX_SECTIONS: usize = 96;

const SCN_EXECUTE: u32 = 0x2000_0000;
const SCN_READ: u32 = 0x4000_0000;
const SCN_WRITE: u32 = 0x8000_0000;

fn machine_name(m: u16) -> &'static str {
    match m {
        0x014c => "i386",
        0x8664 => "x86-64 (AMD64)",
        0x01c0 | 0x01c4 => "ARM (Thumb-2)",
        0xaa64 => "ARM64",
        0xa641 => "ARM64EC",
        0xa64e => "ARM64X",
        0x0200 => "IA-64",
        0x5064 => "RISC-V 64",
        0x0ebc => "EFI byte code",
        0 => "unknown",
        _ => "other",
    }
}

fn subsystem_name(s: u16) -> &'static str {
    match s {
        1 => "native (driver or native process)",
        2 => "Windows GUI",
        3 => "Windows console",
        5 => "OS/2 console",
        7 => "POSIX console",
        9 => "Windows CE GUI",
        10 => "EFI application",
        11 => "EFI boot service driver",
        12 => "EFI runtime driver",
        13 => "EFI ROM",
        14 => "Xbox",
        16 => "Windows boot application",
        _ => "unknown",
    }
}

fn dll_flags(f: u16) -> Vec<&'static str> {
    [
        (0x0020, "HIGH_ENTROPY_VA"),
        (0x0040, "DYNAMIC_BASE (ASLR)"),
        (0x0080, "FORCE_INTEGRITY"),
        (0x0100, "NX_COMPAT (DEP)"),
        (0x0200, "NO_ISOLATION"),
        (0x0400, "NO_SEH"),
        (0x0800, "NO_BIND"),
        (0x1000, "APPCONTAINER"),
        (0x2000, "WDM_DRIVER"),
        (0x4000, "GUARD_CF (CFG)"),
        (0x8000, "TERMINAL_SERVER_AWARE"),
    ]
    .into_iter()
    .filter(|(bit, _)| f & bit != 0)
    .map(|(_, name)| name)
    .collect()
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a Unix timestamp (proleptic Gregorian, UTC).
pub(crate) fn utc(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn dir_present<Pe: ImageNtHeaders>(pe: &PeFile<'_, Pe>, id: usize) -> bool {
    pe.data_directory(id)
        .is_some_and(|d| d.virtual_address.get(LE) != 0 && d.size.get(LE) != 0)
}

/// PE-specific report and the anomalies noticed while building it.
pub(crate) fn details<Pe: ImageNtHeaders>(
    data: &[u8],
    anomalies: &mut Vec<String>,
) -> Result<Value, ToolError> {
    let pe = PeFile::<Pe>::parse(data)
        .map_err(|e| ToolError::Execution(format!("malformed PE file: {e}")))?;
    let fh = pe.nt_headers().file_header();
    let oh = pe.nt_headers().optional_header();
    let machine = fh.machine.get(LE).0;
    let stamp = fh.time_date_stamp.get(LE);
    let chars = fh.characteristics.get(LE).0;
    let subsystem = oh.subsystem().0;
    let dllc = oh.dll_characteristics().0;
    let entry = oh.address_of_entry_point();

    if stamp == 0 {
        anomalies.push("timestamp is zero (stripped or reproducible build)".into());
    } else if u64::from(stamp) > now_secs() + 86_400 {
        anomalies.push("timestamp is in the future (forged, or a reproducible-build hash)".into());
    }

    let table = pe.section_table();
    let mut sections = Vec::new();
    let mut entry_in_exec = false;
    for s in table.iter().take(MAX_SECTIONS) {
        let name = String::from_utf8_lossy(s.raw_name()).into_owned();
        let va = s.virtual_address.get(LE);
        let vsize = s.virtual_size.get(LE);
        let raw_at = s.pointer_to_raw_data.get(LE) as usize;
        let raw_size = s.size_of_raw_data.get(LE) as usize;
        let c = s.characteristics.get(LE).0;
        let bytes = data
            .get(raw_at.min(data.len())..raw_at.saturating_add(raw_size).min(data.len()))
            .unwrap_or(&[]);
        let h = entropy(bytes);
        let perms: String = [(SCN_READ, 'r'), (SCN_WRITE, 'w'), (SCN_EXECUTE, 'x')]
            .iter()
            .map(|(bit, ch)| if c & bit != 0 { *ch } else { '-' })
            .collect();
        if c & SCN_WRITE != 0 && c & SCN_EXECUTE != 0 {
            anomalies.push(format!("section {name:?} is writable and executable"));
        }
        if h > 7.2 && bytes.len() >= 1024 {
            anomalies.push(format!(
                "section {name:?} has entropy {:.2} (compressed, encrypted or packed data)",
                h
            ));
        }
        if raw_size == 0 && vsize > 0x10000 && c & SCN_EXECUTE != 0 {
            anomalies.push(format!(
                "executable section {name:?} has no data on disk but {vsize} bytes in memory (typical of packers)"
            ));
        }
        let end = va.saturating_add(vsize.max(raw_size as u32));
        if c & SCN_EXECUTE != 0 && entry >= va && entry < end {
            entry_in_exec = true;
        }
        sections.push(json!({
            "name": name, "virtual_address": format!("0x{va:x}"), "virtual_size": vsize,
            "raw_offset": format!("0x{raw_at:x}"), "raw_size": raw_size,
            "permissions": perms, "characteristics": format!("0x{c:08x}"), "entropy": round3(h),
        }));
    }
    if table.len() > MAX_SECTIONS {
        anomalies.push(format!(
            "{} sections; only the first {MAX_SECTIONS} are listed",
            table.len()
        ));
    }
    if entry != 0 && !entry_in_exec {
        anomalies.push(format!(
            "entry point 0x{entry:x} is not inside an executable section"
        ));
    }

    Ok(json!({
        "machine": format!("0x{machine:04x} {}", machine_name(machine)),
        "pe_type": if pe.nt_headers().is_type_64() { "PE32+" } else { "PE32" },
        "is_dll": chars & 0x2000 != 0,
        "characteristics": format!("0x{chars:04x}"),
        "timestamp": stamp,
        "timestamp_utc": utc(u64::from(stamp)),
        "subsystem": format!("{subsystem} {}", subsystem_name(subsystem)),
        "dll_characteristics": dll_flags(dllc),
        "image_base": format!("0x{:x}", oh.image_base()),
        "entry_point_rva": format!("0x{entry:x}"),
        "linker_version": format!("{}.{}", oh.major_linker_version(), oh.minor_linker_version()),
        "dotnet_clr_header": dir_present(&pe, 14),
        "authenticode_signature_present": dir_present(&pe, 4),
        "tls_directory": dir_present(&pe, 9),
        "rich_header": pe.rich_header_info().is_some(),
        "sections": sections,
    }))
}

#[cfg(test)]
mod tests {
    use super::utc;

    #[test]
    fn utc_formatting() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(u64::from(u32::MAX)), "2106-02-07T06:28:15Z");
    }
}

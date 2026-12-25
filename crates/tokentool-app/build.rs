//! Pure-Rust Windows PE resource (.rsrc COFF object) generator for TokenTool.
//!
//! Embeds the multi-resolution application icon (`RT_ICON` / `RT_GROUP_ICON`),
//! Win32 file/product version metadata (`RT_VERSION` / `VS_VERSION_INFO`), and
//! a Windows 10/11 Per-Monitor V2 HiDPI manifest (`RT_MANIFEST`) directly into
//! `tokentool.exe` without requiring `windres.exe`, `rc.exe`, or MSVC.

use std::env;
use std::fs;
use std::path::PathBuf;

type ResourceItem = (u32, Vec<u8>);
type ResourceGroup = (u32, Vec<ResourceItem>);

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/brand/tokentool.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    // Only emit Win32 COFF resources when targeting native Windows (skip wasm32/Linux/macOS).
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "x86_64".to_string());
    let (coff_machine, reloc_addr32nb): (u16, u16) = match target_arch.as_str() {
        "x86_64" => (0x8664, 0x0003),  // IMAGE_FILE_MACHINE_AMD64, IMAGE_REL_AMD64_ADDR32NB
        "x86" => (0x014C, 0x0007),     // IMAGE_FILE_MACHINE_I386, IMAGE_REL_I386_DIR32NB
        "aarch64" => (0xAA64, 0x0002), // IMAGE_FILE_MACHINE_ARM64, IMAGE_REL_ARM64_ADDR32NB
        _ => return,
    };

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = manifest_dir.join("assets").join("brand").join("tokentool.ico");
    let ico_bytes = fs::read(&ico_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", ico_path.display()));

    let version_str = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_string());
    let (major, minor, patch) = parse_semver(&version_str);

    let (icon_entries, group_icon_payload) = parse_ico_for_pe(&ico_bytes);
    let version_payload = build_vs_version_info(major, minor, patch, &version_str);
    let manifest_payload = build_win_manifest(major, minor, patch);

    // Resource types MUST be sorted strictly ascending per PE/COFF spec:
    //   3  = RT_ICON
    //   14 = RT_GROUP_ICON
    //   16 = RT_VERSION
    //   24 = RT_MANIFEST
    let mut rt_icon_items: Vec<ResourceItem> = Vec::with_capacity(icon_entries.len());
    for (idx, payload) in icon_entries.into_iter().enumerate() {
        rt_icon_items.push(((idx + 1) as u32, payload));
    }

    let resource_tree: Vec<ResourceGroup> = vec![
        (3, rt_icon_items),
        (14, vec![(1, group_icon_payload)]),
        (16, vec![(1, version_payload)]),
        (24, vec![(1, manifest_payload)]),
    ];

    let coff_obj = build_rsrc_coff_object(coff_machine, reloc_addr32nb, &resource_tree);
    let obj_path = out_dir.join("tokentool_res.o");
    fs::write(&obj_path, coff_obj).expect("failed to write tokentool_res.o");

    // Link ONLY into the main `tokentool` executable (not `tokentool-e2e` or unit tests).
    println!("cargo:rustc-link-arg-bin=tokentool={}", obj_path.display());
}

fn parse_semver(s: &str) -> (u16, u16, u16) {
    let base = s.split('-').next().unwrap_or(s);
    let mut parts = base.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let major = parts.next().unwrap_or(1);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

/// Split a standard `.ico` file into individual `RT_ICON` payloads + `RT_GROUP_ICON` (`GRPICONDIR`).
fn parse_ico_for_pe(ico: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    assert!(ico.len() >= 6, "ICO file too small");
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert_eq!(reserved, 0, "invalid ICO header reserved field");
    assert_eq!(ico_type, 1, "expected ICO type 1");
    assert!(count > 0 && ico.len() >= 6 + count * 16, "truncated ICO directory");

    let mut images = Vec::with_capacity(count);
    let mut grp = Vec::with_capacity(6 + count * 14);
    grp.extend_from_slice(&ico[0..6]);

    for i in 0..count {
        let off = 6 + i * 16;
        let entry = &ico[off..off + 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let img_offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        assert!(
            img_offset.saturating_add(bytes_in_res) <= ico.len(),
            "ICO image entry {i} out of bounds"
        );
        images.push(ico[img_offset..img_offset + bytes_in_res].to_vec());

        // GRPICONDIRENTRY: first 12 bytes identical to ICONDIRENTRY, followed by 2-byte resource ID.
        grp.extend_from_slice(&entry[0..12]);
        grp.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }

    (images, grp)
}

fn encode_utf16_nul(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() + 1) * 2);
    for unit in s.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn pad4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

/// Build a recursive Win32 version resource block (`VS_VERSIONINFO`, `StringFileInfo`, etc.).
fn build_version_block(
    key: &str,
    w_type: u16,
    w_value_len: u16,
    value_bytes: &[u8],
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut buf = Vec::new();
    // Placeholder for wLength (patched at the end).
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&w_value_len.to_le_bytes());
    buf.extend_from_slice(&w_type.to_le_bytes());
    buf.extend_from_slice(&encode_utf16_nul(key));
    pad4(&mut buf);

    if !value_bytes.is_empty() {
        buf.extend_from_slice(value_bytes);
    }

    for child in children {
        pad4(&mut buf);
        buf.extend_from_slice(child);
    }

    let len = u16::try_from(buf.len()).expect("VS_VERSION_INFO block exceeded u16::MAX");
    buf[0..2].copy_from_slice(&len.to_le_bytes());
    buf
}

fn build_vs_version_info(major: u16, minor: u16, patch: u16, version_str: &str) -> Vec<u8> {
    let ver_ms = ((major as u32) << 16) | (minor as u32);
    let ver_ls = (patch as u32) << 16;

    // VS_FIXEDFILEINFO (52 bytes)
    let mut fixed = Vec::with_capacity(52);
    for field in [
        0xFEEF_04BDu32, // dwSignature
        0x0001_0000,    // dwStrucVersion
        ver_ms,         // dwFileVersionMS
        ver_ls,         // dwFileVersionLS
        ver_ms,         // dwProductVersionMS
        ver_ls,         // dwProductVersionLS
        0x0000_003F,    // dwFileFlagsMask (VS_FFI_FILEFLAGSMASK)
        0x0000_0000,    // dwFileFlags
        0x0004_0004,    // dwFileOS (VOS_NT_WINDOWS32)
        0x0000_0001,    // dwFileType (VFT_APP)
        0x0000_0000,    // dwFileSubtype
        0x0000_0000,    // dwFileDateMS
        0x0000_0000,    // dwFileDateLS
    ] {
        fixed.extend_from_slice(&field.to_le_bytes());
    }

    let string_entries: [(&str, &str); 8] = [
        ("CompanyName", "TokenTool-RS Contributors"),
        ("FileDescription", "TokenTool - VTT Token Studio"),
        ("FileVersion", version_str),
        ("InternalName", "tokentool"),
        ("LegalCopyright", "Copyright (c) 2026 TokenTool-RS Contributors (MIT)"),
        ("OriginalFilename", "tokentool.exe"),
        ("ProductName", "TokenTool"),
        ("ProductVersion", version_str),
    ];

    let mut string_blocks = Vec::with_capacity(string_entries.len());
    for (k, v) in string_entries {
        let v_bytes = encode_utf16_nul(v);
        // For text String blocks (wType == 1), wValueLength is the count of UTF-16 code units incl. NUL.
        let v_units = (v_bytes.len() / 2) as u16;
        string_blocks.push(build_version_block(k, 1, v_units, &v_bytes, &[]));
    }

    // StringTable for US English (0x0409) + Unicode (0x04B0)
    let string_table = build_version_block("040904b0", 1, 0, &[], &string_blocks);
    let string_file_info = build_version_block("StringFileInfo", 1, 0, &[], &[string_table]);

    // VarFileInfo -> Translation = (0x0409, 0x04B0)
    let mut translation = Vec::with_capacity(4);
    translation.extend_from_slice(&0x0409u16.to_le_bytes());
    translation.extend_from_slice(&0x04B0u16.to_le_bytes());
    let var_block = build_version_block("Translation", 0, 4, &translation, &[]);
    let var_file_info = build_version_block("VarFileInfo", 1, 0, &[], &[var_block]);

    build_version_block(
        "VS_VERSION_INFO",
        0,
        fixed.len() as u16,
        &fixed,
        &[string_file_info, var_file_info],
    )
}

fn build_win_manifest(major: u16, minor: u16, patch: u16) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{major}.{minor}.{patch}.0" processorArchitecture="*" name="TokenToolRS.TokenTool" type="win32"/>
  <description>TokenTool - VTT Token Studio</description>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
      <supportedOS Id="{{1f676c76-80e1-4239-95bb-83d0f6d0da78}}"/>
      <supportedOS Id="{{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#
    )
    .into_bytes()
}

/// Assemble a self-contained COFF object file with a `.rsrc` section containing
/// the 3-level PE resource directory tree (`Type -> ID -> Lang 0x0409 -> Data`).
fn build_rsrc_coff_object(
    machine: u16,
    reloc_type: u16,
    tree: &[ResourceGroup],
) -> Vec<u8> {
    const LANG_EN_US: u32 = 0x0409;
    const DIR_HDR: usize = 16;
    const DIR_ENT: usize = 8;
    const DATA_ENT: usize = 16;

    // 1. Pre-compute section layout offsets inside `.rsrc`:
    //    [Root Type Dir] [ID Dirs...] [Lang Dirs...] [Data Entries...] [Aligned Payloads...]
    let type_count = tree.len();
    let total_items: usize = tree.iter().map(|(_, items)| items.len()).sum();

    let root_off = 0usize;
    let mut cursor = root_off + DIR_HDR + type_count * DIR_ENT;

    let mut id_dir_offs = Vec::with_capacity(type_count);
    for (_, items) in tree {
        id_dir_offs.push(cursor);
        cursor += DIR_HDR + items.len() * DIR_ENT;
    }

    let mut lang_dir_offs = Vec::with_capacity(total_items);
    for _ in 0..total_items {
        lang_dir_offs.push(cursor);
        cursor += DIR_HDR + DIR_ENT; // 1 language entry (0x0409) per item
    }

    let data_entries_start = cursor;
    cursor += total_items * DATA_ENT;
    // Align first payload to 8 bytes
    cursor = (cursor + 7) & !7;

    let mut payload_offs = Vec::with_capacity(total_items);
    let mut payload_slices: Vec<&[u8]> = Vec::with_capacity(total_items);
    for (_, items) in tree {
        for (_, data) in items {
            payload_offs.push(cursor);
            payload_slices.push(data.as_slice());
            cursor += data.len();
            cursor = (cursor + 7) & !7;
        }
    }

    let mut rsrc = Vec::with_capacity(cursor);

    // Emit Root Type Directory
    emit_dir_header(&mut rsrc, type_count as u16);
    for (ti, (res_type, _)) in tree.iter().enumerate() {
        rsrc.extend_from_slice(&res_type.to_le_bytes());
        rsrc.extend_from_slice(&(0x8000_0000u32 | (id_dir_offs[ti] as u32)).to_le_bytes());
    }

    // Emit Level-2 ID Directories
    let mut item_idx = 0usize;
    for (_, items) in tree {
        emit_dir_header(&mut rsrc, items.len() as u16);
        for (res_id, _) in items {
            rsrc.extend_from_slice(&res_id.to_le_bytes());
            rsrc.extend_from_slice(&(0x8000_0000u32 | (lang_dir_offs[item_idx] as u32)).to_le_bytes());
            item_idx += 1;
        }
    }

    // Emit Level-3 Language Directories (pointing to IMAGE_RESOURCE_DATA_ENTRY)
    for i in 0..total_items {
        emit_dir_header(&mut rsrc, 1);
        let data_ent_off = (data_entries_start + i * DATA_ENT) as u32;
        rsrc.extend_from_slice(&LANG_EN_US.to_le_bytes());
        rsrc.extend_from_slice(&data_ent_off.to_le_bytes());
    }

    // Emit IMAGE_RESOURCE_DATA_ENTRY records + collect ADDR32NB relocations
    let mut reloc_offsets = Vec::with_capacity(total_items);
    for i in 0..total_items {
        let entry_off = rsrc.len() as u32;
        reloc_offsets.push(entry_off);
        rsrc.extend_from_slice(&(payload_offs[i] as u32).to_le_bytes()); // OffsetToData (relocated)
        rsrc.extend_from_slice(&(payload_slices[i].len() as u32).to_le_bytes()); // Size
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    }

    // Emit aligned payloads
    for (i, payload) in payload_slices.iter().enumerate() {
        while rsrc.len() < payload_offs[i] {
            rsrc.push(0);
        }
        rsrc.extend_from_slice(payload);
    }
    while !rsrc.len().is_multiple_of(8) {
        rsrc.push(0);
    }

    // 2. Wrap `.rsrc` into a minimal COFF object file:
    //    [IMAGE_FILE_HEADER: 20] [IMAGE_SECTION_HEADER: 40] [rsrc data] [relocs: 10*N] [symtab: 18] [strtab: 4]
    let raw_data_ptr = 20u32 + 40u32;
    let reloc_ptr = raw_data_ptr + rsrc.len() as u32;
    let symtab_ptr = reloc_ptr + (reloc_offsets.len() as u32) * 10;

    let mut obj = Vec::with_capacity(symtab_ptr as usize + 22);

    // IMAGE_FILE_HEADER (20 bytes)
    obj.extend_from_slice(&machine.to_le_bytes()); // Machine
    obj.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    obj.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    obj.extend_from_slice(&symtab_ptr.to_le_bytes()); // PointerToSymbolTable
    obj.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    obj.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    obj.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // IMAGE_SECTION_HEADER (40 bytes)
    obj.extend_from_slice(b".rsrc\0\0\0"); // Name
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    obj.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    obj.extend_from_slice(&raw_data_ptr.to_le_bytes()); // PointerToRawData
    obj.extend_from_slice(&reloc_ptr.to_le_bytes()); // PointerToRelocations
    obj.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    obj.extend_from_slice(&(reloc_offsets.len() as u16).to_le_bytes()); // NumberOfRelocations
    obj.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    obj.extend_from_slice(&0x4000_0040u32.to_le_bytes()); // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ

    // Section raw data
    obj.extend_from_slice(&rsrc);

    // IMAGE_RELOCATION records (10 bytes each)
    for rva_field_off in reloc_offsets {
        obj.extend_from_slice(&rva_field_off.to_le_bytes()); // VirtualAddress
        obj.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex (0 = .rsrc section symbol)
        obj.extend_from_slice(&reloc_type.to_le_bytes()); // Type (ADDR32NB)
    }

    // IMAGE_SYMBOL (18 bytes) — symbol 0 = static section symbol `.rsrc`
    obj.extend_from_slice(b".rsrc\0\0\0"); // Name
    obj.extend_from_slice(&0u32.to_le_bytes()); // Value
    obj.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    obj.extend_from_slice(&0u16.to_le_bytes()); // Type
    obj.push(3u8); // StorageClass = IMAGE_SYM_CLASS_STATIC
    obj.push(0u8); // NumberOfAuxSymbols

    // COFF String Table (minimum 4-byte length field)
    obj.extend_from_slice(&4u32.to_le_bytes());

    obj
}

fn emit_dir_header(buf: &mut Vec<u8>, id_entries: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&id_entries.to_le_bytes()); // NumberOfIdEntries
}

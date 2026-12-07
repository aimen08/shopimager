//! Hardware details read straight from Windows APIs (SMBIOS, ACPI, storage IOCTLs, IP Helper), so WinPE needs
//! no WMI or PowerShell components.

use std::ptr::{null, null_mut};

use protocol::{DiskInfo, Firmware, MachineInfo, NicInfo};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows_sys::Win32::System::SystemInformation::{
    EnumSystemFirmwareTables, FIRMWARE_TYPE, FirmwareTypeBios, FirmwareTypeUefi, GetFirmwareType,
    GetPhysicallyInstalledSystemMemory, GetSystemFirmwareTable,
};

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;

pub fn collect() -> MachineInfo {
    let smbios = firmware_table(*b"RSMB", 0).map(|raw| smbios_structures(&raw)).unwrap_or_default();
    let system = smbios.iter().find(|s| s.kind == 1);
    let board = smbios.iter().find(|s| s.kind == 2);
    let field = |s: Option<&Structure>, offset| s.map(|s| s.string(offset)).unwrap_or_default();

    let mut manufacturer = field(system, 4);
    let mut model = field(system, 5);
    if is_placeholder(&model) {
        // Self-built PCs: the motherboard says more than "System Product Name".
        manufacturer = field(board, 4);
        model = field(board, 5);
    }
    let mut serial = field(system, 7);
    if is_placeholder(&serial) {
        serial = field(board, 7);
    }
    let uuid = system.and_then(|s| s.formatted.get(8..24)).and_then(format_uuid);
    let cpu = registry_string(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
        .or_else(|| smbios.iter().find(|s| s.kind == 4).map(|s| s.string(0x10)))
        .unwrap_or_default();
    let nics = network_adapters();
    let id = uuid
        .or_else(|| nics.first().map(|n| n.mac.clone()))
        .or_else(|| Some(serial.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "unknown".into());

    MachineInfo {
        id,
        manufacturer: clean(manufacturer),
        model: clean(model),
        serial: clean(serial),
        cpu: cpu.split_whitespace().collect::<Vec<_>>().join(" "),
        ram_bytes: installed_memory(),
        firmware: firmware_type(),
        secure_boot: registry_dword(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled")
            .map(|v| v != 0),
        firmware_key_last5: firmware_product_key().map(|key| key.chars().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect()),
        disks: disks(),
        nics,
        in_winpe: registry_key_exists(r"SYSTEM\CurrentControlSet\Control\MiniNT"),
        agent_version: env!("CARGO_PKG_VERSION").into(),
    }
}

fn is_placeholder(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    v.is_empty()
        || v.chars().all(|c| c == '0' || c == ' ')
        || ["to be filled by o.e.m.", "default string", "system product name", "system serial number", "none", "not specified", "not applicable", "invalid"]
            .contains(&v.as_str())
}

fn clean(value: String) -> String {
    if is_placeholder(&value) { "Unknown".into() } else { value.trim().to_string() }
}

// ---------------------------------------------------------------- firmware tables

fn firmware_table(provider: [u8; 4], id: u32) -> Option<Vec<u8>> {
    let provider = u32::from_be_bytes(provider);
    let size = unsafe { GetSystemFirmwareTable(provider, id, null_mut(), 0) };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(provider, id, buf.as_mut_ptr(), size) };
    if got == 0 || got > size {
        return None;
    }
    buf.truncate(got as usize);
    Some(buf)
}

/// The OEM Windows key many PCs carry in the ACPI MSDM table. Windows activates with it automatically when the
/// matching edition is installed.
fn firmware_product_key() -> Option<String> {
    let provider = u32::from_be_bytes(*b"ACPI");
    let size = unsafe { EnumSystemFirmwareTables(provider, null_mut(), 0) };
    if size == 0 {
        return None;
    }
    let mut ids = vec![0u8; size as usize];
    unsafe { EnumSystemFirmwareTables(provider, ids.as_mut_ptr(), size) };
    let msdm = ids.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).find(|id| id.to_le_bytes() == *b"MSDM")?;
    let table = firmware_table(*b"ACPI", msdm)?;
    // ACPI header (36 bytes) + version, reserved, data type, reserved, data length (5 × u32), then the key.
    let len = u32::from_le_bytes(table.get(52..56)?.try_into().ok()?) as usize;
    let key = String::from_utf8_lossy(table.get(56..56 + len.min(64))?).trim_end_matches('\0').trim().to_string();
    (key.len() == 29).then_some(key)
}

struct Structure {
    kind: u8,
    formatted: Vec<u8>,
    strings: Vec<String>,
}

impl Structure {
    /// The string a byte at `offset` points to (1-based index into the string set; 0 means none).
    fn string(&self, offset: usize) -> String {
        match self.formatted.get(offset).copied() {
            Some(index) if index > 0 => self.strings.get(index as usize - 1).cloned().unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// Parses GetSystemFirmwareTable('RSMB') output: an 8-byte header, then SMBIOS structures, each a formatted
/// area followed by NUL-terminated strings and an extra NUL.
fn smbios_structures(raw: &[u8]) -> Vec<Structure> {
    let Some(len) = raw.get(4..8).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else {
        return Vec::new();
    };
    let table = &raw[8..(8 + len).min(raw.len())];
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= table.len() {
        let kind = table[i];
        let formatted_len = table[i + 1] as usize;
        if formatted_len < 4 || i + formatted_len > table.len() {
            break;
        }
        let formatted = table[i..i + formatted_len].to_vec();
        let mut j = i + formatted_len;
        let mut strings = Vec::new();
        if table.get(j..j + 2) == Some(&[0, 0]) {
            j += 2;
        } else {
            while j < table.len() {
                let start = j;
                while j < table.len() && table[j] != 0 {
                    j += 1;
                }
                if j == start {
                    j += 1;
                    break;
                }
                strings.push(String::from_utf8_lossy(&table[start..j]).trim().to_string());
                j += 1;
            }
        }
        out.push(Structure { kind, formatted, strings });
        if kind == 127 {
            break;
        }
        i = j;
    }
    out
}

/// SMBIOS 2.6+ stores the first three UUID fields little-endian.
fn format_uuid(b: &[u8]) -> Option<String> {
    if b.len() < 16 || b.iter().all(|x| *x == 0) || b.iter().all(|x| *x == 0xff) {
        return None;
    }
    Some(format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9],
        b[10..16].iter().map(|x| format!("{x:02X}")).collect::<String>()
    ))
}

// ---------------------------------------------------------------- registry, memory, firmware type

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn registry_string(path: &str, name: &str) -> Option<String> {
    let (path, name) = (wide(path), wide(name));
    let mut size = 0u32;
    let rc = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, path.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size)
    };
    if rc != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let rc = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, path.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]).trim().to_string())
}

fn registry_dword(path: &str, name: &str) -> Option<u32> {
    let (path, name) = (wide(path), wide(name));
    let (mut value, mut size) = (0u32, 4u32);
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (rc == ERROR_SUCCESS).then_some(value)
}

fn registry_key_exists(path: &str) -> bool {
    let path = wide(path);
    let mut key: HKEY = null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) };
    if rc == ERROR_SUCCESS {
        unsafe { RegCloseKey(key) };
        true
    } else {
        false
    }
}

fn installed_memory() -> u64 {
    let mut kilobytes = 0u64;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut kilobytes) } != 0 { kilobytes * 1024 } else { 0 }
}

fn firmware_type() -> Firmware {
    let mut kind: FIRMWARE_TYPE = 0;
    if unsafe { GetFirmwareType(&mut kind) } == 0 {
        return Firmware::Unknown;
    }
    match kind {
        k if k == FirmwareTypeUefi => Firmware::Uefi,
        k if k == FirmwareTypeBios => Firmware::Bios,
        _ => Firmware::Unknown,
    }
}

// ---------------------------------------------------------------- disks

/// Fresh details for one disk (the install checks the disk again right before erasing it).
pub fn disk(number: u32) -> Option<DiskInfo> {
    let path = wide(&format!(r"\\.\PhysicalDrive{number}"));
    let handle = unsafe { CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let disk = describe_disk(handle, number);
    unsafe { CloseHandle(handle) };
    Some(disk)
}

fn disks() -> Vec<DiskInfo> {
    (0..64u32)
        .filter_map(|number| {
            let path = wide(&format!(r"\\.\PhysicalDrive{number}"));
            // No read/write access needed for these queries.
            let handle = unsafe {
                CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
            };
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let disk = describe_disk(handle, number);
            unsafe { CloseHandle(handle) };
            Some(disk)
        })
        .collect()
}

fn ioctl(handle: HANDLE, code: u32, input: &[u8], output: &mut [u8]) -> Option<usize> {
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            code,
            input.as_ptr().cast(),
            input.len() as u32,
            output.as_mut_ptr().cast(),
            output.len() as u32,
            &mut returned,
            null_mut(),
        )
    };
    (ok != 0).then_some(returned as usize)
}

fn describe_disk(handle: HANDLE, number: u32) -> DiskInfo {
    let mut disk = DiskInfo {
        number,
        model: String::new(),
        serial: String::new(),
        size_bytes: 0,
        bus: "Unknown".into(),
        removable: false,
    };
    // STORAGE_PROPERTY_QUERY { StorageDeviceProperty, PropertyStandardQuery } → STORAGE_DEVICE_DESCRIPTOR.
    let mut buf = vec![0u8; 4096];
    if let Some(n) = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, &[0u8; 12], &mut buf) {
        let d = &buf[..n];
        let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
        let text_at = |offset: u32| -> String {
            let Some(s) = d.get(offset as usize..).filter(|_| offset != 0) else { return String::new() };
            let end = s.iter().position(|b| *b == 0).unwrap_or(s.len());
            String::from_utf8_lossy(&s[..end]).trim().to_string()
        };
        disk.removable = d.get(10) == Some(&1);
        let vendor = text_at(u32_at(12));
        let product = text_at(u32_at(16));
        disk.serial = text_at(u32_at(24)).trim_end_matches('.').to_string();
        disk.bus = bus_name(u32_at(28)).into();
        disk.model = if vendor.is_empty() || product.to_ascii_lowercase().starts_with(&vendor.to_ascii_lowercase()) {
            product
        } else {
            format!("{vendor} {product}")
        };
    }
    // DISK_GEOMETRY (24 bytes) followed by DiskSize.
    let mut geometry = [0u8; 256];
    if let Some(n) = ioctl(handle, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geometry) {
        if n >= 32 {
            disk.size_bytes = u64::from_le_bytes(geometry[24..32].try_into().unwrap());
        }
    }
    if disk.model.is_empty() {
        disk.model = "Unknown disk".into();
    }
    disk
}

fn bus_name(bus: u32) -> &'static str {
    match bus {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD card",
        13 => "MMC",
        14 | 15 => "Virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        19 => "UFS",
        _ => "Unknown",
    }
}

// ---------------------------------------------------------------- network

fn network_adapters() -> Vec<NicInfo> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32 * 1024;
    // u64 elements keep the buffer aligned for IP_ADAPTER_ADDRESSES_LH.
    let mut buf = vec![0u64; size as usize / 8];
    loop {
        let rc = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, null(), buf.as_mut_ptr().cast(), &mut size) };
        if rc == ERROR_BUFFER_OVERFLOW {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            continue;
        }
        if rc != ERROR_SUCCESS {
            return Vec::new();
        }
        break;
    }
    let mut out = Vec::new();
    let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !adapter.is_null() {
        let a = unsafe { &*adapter };
        if a.IfType != IF_TYPE_SOFTWARE_LOOPBACK && a.PhysicalAddressLength == 6 {
            let mac = a.PhysicalAddress[..6].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":");
            let mut ipv4 = Vec::new();
            let mut unicast = a.FirstUnicastAddress;
            while !unicast.is_null() {
                let u = unsafe { &*unicast };
                let sockaddr = u.Address.lpSockaddr;
                if !sockaddr.is_null() && unsafe { (*sockaddr).sa_family } == AF_INET {
                    let b = unsafe { (*(sockaddr as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b };
                    ipv4.push(format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4));
                }
                unicast = u.Next;
            }
            out.push(NicInfo { name: unsafe { from_wide_ptr(a.Description) }, mac, ipv4 });
        }
        adapter = a.Next;
    }
    out
}

unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smbios_structures_and_strings() {
        // Header (8 bytes) + type 1 with 3 strings + type 2 with no strings + end-of-table.
        let mut table = vec![1u8, 27, 0x01, 0x00, 1, 2, 0, 3];
        table.extend_from_slice(&[0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 1, 2, 3, 4, 5, 6, 7, 8]);
        table.extend_from_slice(&[0, 0, 0]);
        table.extend_from_slice(b"Dell Inc.\0Latitude 5420\0ABC1234\0\0");
        table.extend_from_slice(&[2, 4, 0x02, 0x00, 0, 0]);
        table.extend_from_slice(&[127, 4, 0xff, 0xff, 0, 0]);
        let mut raw = vec![0, 3, 4, 0];
        raw.extend_from_slice(&(table.len() as u32).to_le_bytes());
        raw.extend_from_slice(&table);

        let s = smbios_structures(&raw);
        assert_eq!(s.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![1, 2, 127]);
        assert_eq!(s[0].string(4), "Dell Inc.");
        assert_eq!(s[0].string(5), "Latitude 5420");
        assert_eq!(s[0].string(6), "");
        assert_eq!(s[0].string(7), "ABC1234");
        assert_eq!(format_uuid(&s[0].formatted[8..24]).unwrap(), "76543210-BA98-FEDC-0102-030405060708");
    }

    #[test]
    fn spots_placeholder_values() {
        assert!(is_placeholder("To be filled by O.E.M."));
        assert!(is_placeholder("  "));
        assert!(is_placeholder("0000000"));
        assert!(!is_placeholder("Latitude 5420"));
    }

    #[test]
    fn big_label_is_five_rows() {
        let rows = crate::screen::big_text_for_test("PC 12");
        assert_eq!(rows.len(), 5);
        assert!(rows[0].contains('\u{2588}'));
    }
}
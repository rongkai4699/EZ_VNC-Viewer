use crate::app::*;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, Cryptography::*},
    Storage::FileSystem::*,
    System::{DataExchange::*, Memory::*},
};
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid hex length".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "Invalid hexadecimal value".into())
        })
        .collect()
}
pub fn random_key() -> String {
    let mut key = [0u8; 32];
    SystemRandom::new().fill(&mut key).unwrap();
    hex(&key)
}
pub fn fingerprint(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}
pub fn vnc_password_hex(password: &str) -> Result<String, String> {
    use des::{
        cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit},
        Des,
    };
    if password.is_empty()
        || password.len() > 8
        || !password.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
    {
        return Err("VNC password must be 1-8 ASCII characters".into());
    }
    let key =
        Des::new_from_slice(&[23u8, 82, 107, 6, 35, 78, 88, 7].map(u8::reverse_bits)).unwrap();
    let mut block = GenericArray::default();
    block[..password.len()].copy_from_slice(password.as_bytes());
    key.encrypt_block(&mut block);
    Ok(format!("{}00", hex(&block)))
}
pub fn protect(data: &[u8], machine: bool) -> Result<Vec<u8>, String> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = std::mem::zeroed();
        if CryptProtectData(
            &input,
            wide("VNC Suite").as_ptr(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN
                | if machine {
                    CRYPTPROTECT_LOCAL_MACHINE
                } else {
                    0
                },
            &mut output,
        ) == 0
        {
            return Err(win_error("Protect data"));
        }
        let output: CRYPT_INTEGER_BLOB = output;
        let value = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Ok(value)
    }
}
pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = std::mem::zeroed();
        if CryptUnprotectData(
            &input,
            null_mut(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        ) == 0
        {
            return Err(win_error(
                "Decrypt saved data (re-enter the key on this PC)",
            ));
        }
        let output: CRYPT_INTEGER_BLOB = output;
        let value = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Ok(value)
    }
}
pub fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    unsafe {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;OW)").as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(win_error("Build private file ACL"));
        }
        let attributes = windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>()
                as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            wide(path).as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        LocalFree(descriptor as _);
        if handle == INVALID_HANDLE_VALUE {
            return Err(win_error("Create private request"));
        }
        use std::{io::Write, os::windows::io::FromRawHandle};
        let mut file = fs::File::from_raw_handle(handle);
        file.write_all(data)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())
    }
}
pub fn copy_text(text: &str) -> Result<(), String> {
    unsafe {
        let data = wide(text);
        if OpenClipboard(null_mut()) == 0 {
            return Err(win_error("Open clipboard"));
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if memory.is_null() {
            CloseClipboard();
            return Err("Clipboard allocation failed".into());
        }
        let target = GlobalLock(memory);
        std::ptr::copy_nonoverlapping(
            data.as_ptr() as *const u8,
            target as *mut u8,
            data.len() * 2,
        );
        GlobalUnlock(memory);
        if SetClipboardData(13, memory).is_null() {
            GlobalFree(memory);
            CloseClipboard();
            return Err(win_error("Set clipboard"));
        }
        CloseClipboard();
        Ok(())
    }
}
pub fn validate_host(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 253
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return Err("Host must be an IPv4 address or DNS name without a scheme or port".into());
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dpapi_roundtrip_and_tamper_rejection() {
        for machine in [false, true] {
            let key = unhex(&random_key()).unwrap();
            let mut encrypted = protect(&key, machine).unwrap();
            assert_ne!(encrypted, key);
            assert_eq!(unprotect(&encrypted).unwrap(), key);
            let end = encrypted.len() - 1;
            encrypted[end] ^= 1;
            assert!(unprotect(&encrypted).is_err());
        }
    }
    #[test]
    fn host_and_hex_reject_command_or_path_input() {
        assert_eq!(validate_host(" 192.168.200.25 ").unwrap(), "192.168.200.25");
        for invalid in [
            "-connect x",
            "http://server",
            "host::5900",
            "a/b",
            "a b",
            "",
        ] {
            assert!(validate_host(invalid).is_err());
        }
        for invalid in ["a", "zz", "密碼"] {
            assert!(unhex(invalid).is_err());
        }
        assert_eq!(unhex("00aF").unwrap(), [0, 175]);
    }
}

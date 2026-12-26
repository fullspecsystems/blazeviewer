//! **Whether a downloaded piece of code is ours** (task #308): our Authenticode signature, checked before a
//! component's DLL is loaded. It comes on top of the SHA-256 compiled into the app, which pins the exact
//! bytes; the signature says it's FullSpec Systems' code, and Smart App Control needs it anyway.
//!
//! `WinVerifyTrust` alone accepts any trusted signer, so the signer's chain is also checked: our name, and
//! Microsoft's Azure Trusted Signing chain above it. Its certificates last about three days, so no
//! thumbprint is pinned; the signature's timestamp keeps it valid after the certificate expires, which
//! `WinVerifyTrust` handles. No revocation check over the network: loading never waits on one.

use std::path::Path;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::{
    CertGetNameStringW, CERT_CONTEXT, CERT_NAME_SIMPLE_DISPLAY_TYPE,
};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

/// Our signing certificate's common name (`CN=FullSpec Systems, O=FullSpec Systems, …`).
const OURS: &str = "FullSpec Systems";
/// Above it, whichever of Microsoft's issuing CAs signed it that day, these two.
const MICROSOFT: [&str; 2] = [
    "Microsoft ID Verified Code Signing PCA 2021",
    "Microsoft Identity Verification Root Certificate Authority 2020",
];

/// `Ok` when `path` carries a valid Authenticode signature by FullSpec Systems, through Microsoft's chain.
pub fn signed_by_us(path: &Path) -> Result<(), String> {
    let chain = signer_chain(path)?;
    let leaf = chain.first().map(String::as_str);
    if leaf != Some(OURS) {
        return Err(format!(
            "{} is signed by {}, not by us",
            name(path),
            leaf.unwrap_or("nobody")
        ));
    }
    for ca in MICROSOFT {
        if !chain.iter().any(|c| c == ca) {
            return Err(format!("{}'s signature isn't through {ca}", name(path)));
        }
    }
    Ok(())
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The names in the signer's certificate chain, from the signer up to the root, once `WinVerifyTrust`
/// has accepted the signature.
fn signer_chain(path: &Path) -> Result<Vec<String>, String> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` and `file` outlive both calls; the state is closed below whatever the answer.
    let verdict = unsafe {
        WinVerifyTrust(
            HWND(std::ptr::null_mut()),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut _,
        )
    };
    let names = if verdict == 0 {
        Ok(chain_names(&data))
    } else {
        Err(format!(
            "{} has no valid signature (0x{:08x})",
            name(path),
            verdict as u32
        ))
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: closes the state the first call opened.
    unsafe {
        WinVerifyTrust(
            HWND(std::ptr::null_mut()),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut _,
        );
    }
    names
}

fn chain_names(data: &WINTRUST_DATA) -> Vec<String> {
    // SAFETY: the verification state is open; these helpers return pointers into it, read before it's closed.
    unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if provider.is_null() {
            return Vec::new();
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).pChainContext.is_null() {
            return Vec::new();
        }
        let chain = &*(*signer).pChainContext;
        if chain.cChain == 0 || chain.rgpChain.is_null() {
            return Vec::new();
        }
        let simple = &**chain.rgpChain;
        let elements = std::slice::from_raw_parts(simple.rgpElement, simple.cElement as usize);
        elements
            .iter()
            .filter_map(|e| e.as_ref())
            .map(|e| cert_name(e.pCertContext))
            .collect()
    }
}

fn cert_name(cert: *const CERT_CONTEXT) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `cert` is a live certificate in the chain; the buffer's length is given.
    let n =
        unsafe { CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsigned_file_is_refused() {
        // The test binary itself is never signed.
        let exe = std::env::current_exe().unwrap();
        let refused = signed_by_us(&exe).unwrap_err();
        assert!(refused.contains("no valid signature"), "{refused}");
    }

    /// Someone else's valid signature is refused too: `WinVerifyTrust` alone would accept it.
    #[test]
    fn another_publishers_signature_is_refused() {
        let others = [
            r"C:\Program Files\Git\git-bash.exe",
            r"C:\Program Files\Git\cmd\git.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
        ];
        let Some(file) = others.iter().map(Path::new).find(|p| p.is_file()) else {
            eprintln!("no file signed by another publisher here; skipped");
            return;
        };
        let refused = signed_by_us(file).unwrap_err();
        assert!(refused.contains("not by us"), "{refused}");
    }

    /// One of our released DLLs passes, where a release is installed.
    #[test]
    fn our_released_code_passes() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let current = Path::new(&local).join("BlazeViewer").join("current");
        let Some(dll) = std::fs::read_dir(&current).ok().and_then(|d| {
            d.flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "dll"))
        }) else {
            eprintln!("no installed release here; skipped");
            return;
        };
        signed_by_us(&dll).unwrap_or_else(|why| panic!("{why}"));
    }
}

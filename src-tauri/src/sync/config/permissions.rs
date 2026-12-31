use std::fs;
#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::io::ErrorKind;
use std::path::Path;

#[cfg(windows)]
pub(super) const WRITE_DAC: u32 = 0x0004_0000;

#[cfg(windows)]
struct WinHandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WinHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
pub(super) struct LocalFreeGuard(pub(super) *mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for LocalFreeGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::LocalFree(self.0);
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn current_process_token_user_buf() -> std::io::Result<Vec<usize>> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FALSE, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, IsValidSid, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == FALSE {
        return Err(std::io::Error::last_os_error());
    }
    let _token_guard = WinHandleGuard(token);

    let mut required_len: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut required_len)
    };
    if ok != FALSE || required_len == 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || required_len == 0 {
            return Err(err);
        }
    }

    if (required_len as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "process token user buffer smaller than TOKEN_USER",
        ));
    }

    let word_count = (required_len as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buf = vec![0usize; word_count];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            required_len,
            &mut required_len,
        )
    };
    if ok == FALSE {
        return Err(std::io::Error::last_os_error());
    }
    if (required_len as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "process token user buffer smaller than TOKEN_USER",
        ));
    }

    let user_sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    if user_sid.is_null() || unsafe { IsValidSid(user_sid) } == FALSE {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "invalid process token user SID",
        ));
    }

    Ok(buf)
}

/// Apply a protected owner-only DACL (`GENERIC_ALL`, inheritance disabled) to `file`.
///
/// The handle must have `WRITE_DAC` permission (e.g., opened with
/// `OpenOptionsExt::access_mode(GENERIC_WRITE | WRITE_DAC)` or `WRITE_DAC`).
#[cfg(windows)]
pub(super) fn apply_owner_only_dacl(file: &fs::File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_ALL};
    use windows_sys::Win32::Security::Authorization::{
        SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SET_ACCESS,
        SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION,
        TOKEN_USER,
    };

    let token_user_buf = current_process_token_user_buf()?;
    let user_sid = unsafe { (*(token_user_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };

    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: GENERIC_ALL,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user_sid.cast(),
        },
    };

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let status = unsafe { SetEntriesInAclW(1, &ea, std::ptr::null(), &mut new_dacl) };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }
    let _dacl_guard = LocalFreeGuard(new_dacl.cast());

    let status = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_dacl,
            std::ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }

    Ok(())
}

#[cfg(windows)]
fn warn_windows_acl_gap(path: &Path, err: &std::io::Error) {
    // Unix 0600 mode bits do not apply on Windows. If applying an explicit
    // protected owner-only DACL fails, the fallback token file may still
    // inherit the parent app-data directory ACL (typically user-profile scoped).
    tracing::warn!(
        path = %path.display(),
        error = %err,
        "OS keychain unavailable on Windows and failed to apply owner-only DACL to fallback token file; file may inherit app-data directory ACLs"
    );
}

#[cfg(windows)]
pub(super) fn tighten_windows_token_permissions(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_WRITE;

    let file = match OpenOptions::new()
        .write(true)
        .access_mode(GENERIC_WRITE | WRITE_DAC)
        .open(path)
    {
        Ok(f) => f,
        Err(err) => {
            warn_windows_acl_gap(path, &err);
            return;
        }
    };
    if let Err(err) = apply_owner_only_dacl(&file) {
        warn_windows_acl_gap(path, &err);
    }
}

#[cfg(unix)]
pub(super) fn open_regular_file_tightened(path: &Path) -> std::io::Result<fs::File> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mode = meta.permissions().mode() & 0o777;
    if (mode & 0o077) != 0 {
        tracing::warn!(
            mode = %format_args!("{mode:o}"),
            path = %path.display(),
            "Tightening lax permissions on file to 600"
        );
        let perms = fs::Permissions::from_mode(0o600);
        if let Err(err) = file.set_permissions(perms) {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "Failed to tighten permissions on file"
            );
        }
    }
    Ok(file)
}

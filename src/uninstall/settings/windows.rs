use std::{
    fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
            ReplaceFileW,
        },
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ,
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        },
    },
    w,
};

pub(super) fn check_profile(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("reparse point"));
    }
    let file = fs::File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file stays open and info is writable for this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.nNumberOfLinks != 1 {
        return Err(io::Error::other("multiple links"));
    }
    Ok(())
}

pub(super) fn replace_profile(path: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    // SAFETY: all paths are NUL-terminated for this call. Require ACL preservation.
    if unsafe {
        ReplaceFileW(
            wide(path).as_ptr(),
            wide(replacement).as_ptr(),
            wide(backup).as_ptr(),
            0,
            null(),
            null(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) struct Edit {
    kind: u32,
    original: String,
    updated: String,
}

impl Edit {
    pub(super) fn inspect(binary: &str) -> io::Result<Option<Self>> {
        let (kind, original) = Environment::open(KEY_QUERY_VALUE)?.read_path()?;
        if original.contains('"') || binary.contains([';', '%']) {
            return Err(io::Error::other("ambiguous PATH"));
        }
        let updated = super::lines::remove_windows_entry(&original, binary);
        Ok((updated != original).then_some(Self {
            kind,
            original,
            updated,
        }))
    }

    pub(super) fn apply(self) -> io::Result<()> {
        let key = Environment::open(KEY_QUERY_VALUE | KEY_SET_VALUE)?;
        if key.read_path()? != (self.kind, self.original) {
            return Err(io::Error::other("user PATH changed after inspection"));
        }
        let value = self.updated.encode_utf16().chain([0]).collect::<Vec<_>>();
        // SAFETY: the key stays open; size includes the UTF-16 terminator.
        check_status(unsafe {
            RegSetValueExW(
                key.0,
                w!("Path"),
                0,
                self.kind,
                value.as_ptr().cast(),
                (2 * value.len()) as u32,
            )
        })
    }
}

struct Environment(HKEY);

impl Environment {
    fn open(access: u32) -> io::Result<Self> {
        let mut key = null_mut();
        // SAFETY: key is a writable handle slot; only a successful open is owned.
        check_status(unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, w!("Environment"), 0, access, &mut key)
        })?;
        Ok(Self(key))
    }

    fn read_path(&self) -> io::Result<(u32, String)> {
        let mut data = vec![0u16; 32768];
        let mut size = (data.len() * 2) as u32;
        let mut kind = 0;
        // SAFETY: size bounds the writable byte buffer; the key remains open.
        check_status(unsafe {
            RegQueryValueExW(
                self.0,
                w!("Path"),
                null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut size,
            )
        })?;
        data.truncate(size as usize / 2);
        let invalid = || io::Error::other("unsupported user PATH value");
        if !matches!(kind, REG_SZ | REG_EXPAND_SZ)
            || !size.is_multiple_of(2)
            || data.pop() != Some(0)
            || data.contains(&0)
        {
            return Err(invalid());
        }
        Ok((kind, String::from_utf16(&data).map_err(|_| invalid())?))
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: this object owns exactly one open registry key.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check_status(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

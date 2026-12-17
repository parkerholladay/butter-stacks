use std::{
    fs::{self, File},
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr::{from_mut, null_mut},
};

use windows_sys::Win32::{
    Foundation::HANDLE,
    Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAceEx, CONTAINER_INHERIT_ACE,
        GetTokenInformation, InitializeAcl, OBJECT_INHERIT_ACE, SE_DACL_PRESENT, SE_DACL_PROTECTED,
        SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_ALL_ACCESS,
        FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle, GetVolumeInformationByHandleW,
    },
    System::SystemServices::{FILE_PERSISTENT_ACLS, SECURITY_DESCRIPTOR_REVISION},
};

pub(super) fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(super) fn has_single_link(path: &Path) -> io::Result<bool> {
    let file = File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle stays open and info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.nNumberOfLinks == 1)
}

fn require_acls(file: &File) -> io::Result<()> {
    let mut flags = 0;
    // SAFETY: the file handle is live; only flags is requested, all other outputs are optional.
    if unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::other(
            "volume does not support private file permissions",
        ));
    }
    Ok(())
}

fn create_private_directory(path: &Path) -> io::Result<Stage> {
    // GetCurrentProcessToken() is a Windows SDK macro for this pseudo-handle.
    const PROCESS_TOKEN: HANDLE = -4isize as HANDLE;
    const USER_SIZE: usize = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
    const ACL_SIZE: usize =
        size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize;
    let mut user = [0usize; USER_SIZE.div_ceil(size_of::<usize>())];
    let token_user = user.as_mut_ptr().cast::<TOKEN_USER>();
    let mut written = 0;
    let mut storage = [0u32; ACL_SIZE.div_ceil(size_of::<u32>())];
    let acl = storage.as_mut_ptr().cast::<ACL>();
    let path_wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both aligned buffers include space for a maximum SID. TokenUser supplies
    // the SID inside user; AddAccessAllowedAceEx copies it before either buffer drops.
    unsafe {
        if GetTokenInformation(
            PROCESS_TOKEN,
            TokenUser,
            token_user.cast(),
            USER_SIZE as u32,
            &mut written,
        ) == 0
            || InitializeAcl(acl, ACL_SIZE as u32, ACL_REVISION) == 0
            || AddAccessAllowedAceEx(
                acl,
                ACL_REVISION,
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                FILE_ALL_ACCESS,
                (*token_user).User.Sid,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut descriptor = SECURITY_DESCRIPTOR {
        Revision: SECURITY_DESCRIPTOR_REVISION as u8,
        Control: SE_DACL_PRESENT | SE_DACL_PROTECTED,
        Dacl: acl,
        ..Default::default()
    };
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: from_mut(&mut descriptor).cast(),
        bInheritHandle: 0,
    };
    // SAFETY: path is NUL-terminated; the absolute descriptor and its ACL live through creation.
    if unsafe { CreateDirectoryW(path_wide.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Stage(path.to_owned()))
}

pub(super) fn create_stage(directory: &Path) -> io::Result<Stage> {
    create_private_stage(directory, ".bs-upgrade-")
}

pub(crate) fn create_private_stage(directory: &Path, prefix: &str) -> io::Result<Stage> {
    create_stage_for(&directory.join(super::BINARY), prefix)
}

pub(crate) fn create_profile_stage(profile: &Path) -> io::Result<Stage> {
    create_stage_for(profile, ".bs-profile-")
}

fn create_stage_for(file: &Path, prefix: &str) -> io::Result<Stage> {
    let directory = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    require_acls(&File::open(file)?)?;
    // make_in supplies collision-resistant names; Stage owns recursive directory cleanup.
    Ok(tempfile::Builder::new()
        .prefix(prefix)
        .disable_cleanup(true)
        .make_in(directory, create_private_directory)?
        .into_file())
}

pub(crate) struct Stage(PathBuf);

impl Stage {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn keep(mut self) -> PathBuf {
        std::mem::take(&mut self.0)
    }

    pub fn close(self) -> io::Result<()> {
        fs::remove_dir_all(self.keep())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

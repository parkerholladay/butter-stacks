use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

use sha2::{Digest, Sha256};

use super::{BINARY, CliResult, Release, download, failure};

fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(digest, "{byte:02x}").unwrap();
    }
    digest
}

pub(super) fn digest(path: &Path) -> io::Result<String> {
    Ok(sha256(&std::fs::read(path)?))
}

pub(super) fn stage(release: &Release, candidate: &Path) -> CliResult<()> {
    let name = &release.archive;
    let bytes = download(&format!("download/v{}/{name}", release.version))?;
    if sha256(&bytes) != release.digest {
        return Err(
            failure(format!("SHA256 mismatch for {name}")).text("; verify the release and retry")
        );
    }
    let stem = name
        .strip_suffix(".tar.gz")
        .or_else(|| name.strip_suffix(".zip"))
        .unwrap();
    let member = format!("{stem}/{BINARY}");
    let mut output =
        File::create_new(candidate).map_err(|e| failure("cannot stage bs").detail(e))?;
    #[cfg(unix)]
    let result = extract_tar(&bytes, &member, &mut output);
    #[cfg(windows)]
    let result = extract_zip(&bytes, &member, &mut output);
    result.map_err(|e| {
        failure(format!("cannot extract {member}"))
            .detail(e)
            .text("; verify the release and retry")
    })
}

fn invalid_member() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "expected exactly one regular executable",
    )
}

fn copy_member(
    mut entry: impl Read,
    output: &mut impl Write,
    found: &mut bool,
    regular: bool,
) -> io::Result<()> {
    if *found || !regular {
        return Err(invalid_member());
    }
    io::copy(&mut entry, output)?;
    *found = true;
    Ok(())
}

#[cfg(unix)]
fn extract_tar(bytes: &[u8], member: &str, output: &mut impl Write) -> io::Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut found = false;
    for entry in tar.entries()? {
        let entry = entry?;
        if entry.path_bytes() == member.as_bytes() {
            let regular = entry.header().entry_type().is_file();
            copy_member(entry, output, &mut found, regular)?;
        }
    }
    io::copy(&mut tar.into_inner(), &mut io::sink())?;
    found.then_some(()).ok_or_else(invalid_member)
}

#[cfg(any(windows, test))]
fn extract_zip(bytes: &[u8], member: &str, output: &mut impl Write) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))?;
    if zip.has_duplicate_names() {
        return Err(invalid_member());
    }
    let mut found = false;
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        if entry.name()?.replace('\\', "/") == member {
            let attrs = entry.external_attributes();
            let regular =
                matches!(attrs >> 16 & 0xf000, 0 | 0x8000) && attrs & (0x10 | 0x40 | 0x400) == 0;
            copy_member(entry, output, &mut found, regular)?;
        }
    }
    found.then_some(()).ok_or_else(invalid_member)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(names: &[&str]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for name in names {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"executable").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_windows_paths_but_rejects_duplicate_zip_members() {
        let member = "folder/bs.exe";
        let mut output = Vec::new();
        let mut duplicate = make_zip(&[member, "folder/bx.exe"]);
        for i in 0..=duplicate.len() - member.len() {
            if duplicate[i..].starts_with(b"folder/bx.exe") {
                duplicate[i + 8] = b's';
            }
        }

        extract_zip(&make_zip(&["folder\\bs.exe"]), member, &mut output).unwrap();

        assert_eq!(output, b"executable");
        assert!(extract_zip(&duplicate, member, &mut Vec::new()).is_err());
        assert!(extract_zip(&make_zip(&["other"]), member, &mut Vec::new()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_missing_duplicate_and_link_tar_members() {
        use tar::EntryType::{Regular, Symlink};
        for entries in [vec![], vec![Regular, Regular], vec![Symlink]] {
            let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gzip);
            for kind in entries {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(kind);
                header.set_size(0);
                header.set_mode(0o755);
                tar.append_data(&mut header, "folder/bs", io::empty())
                    .unwrap();
            }
            let bytes = tar.into_inner().unwrap().finish().unwrap();

            assert!(extract_tar(&bytes, "folder/bs", &mut Vec::new()).is_err());
        }
    }
}

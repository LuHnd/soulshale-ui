//! `soulshale-ui-pack`: the shared resource pack every plugin contributes files to.

use crate::abi::{self, PackFile, UiPack};
use crate::{Error, Result, settle, settle_unit};

/// The state of the shared pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackInfo {
    /// `OFF` (no pack server), `BUILDING` (first build pending) or `READY`.
    pub state: u32,
    pub revision: u64,
    pub files: u32,
    pub bytes: u64,
    /// 40 lowercase hex characters, empty when not ready.
    pub sha1: String,
}

impl PackInfo {
    pub fn ready(&self) -> bool {
        self.state == abi::pack_info_state::READY
    }
}

#[derive(Clone, Copy)]
pub struct PackService {
    table: &'static UiPack,
}

impl PackService {
    pub(crate) fn new(table: &'static UiPack) -> PackService {
        PackService { table }
    }

    /// Atomically adds or replaces files (`assets/<owner>/...`). `Ok(false)`: identical bytes,
    /// nothing changed and no rebuild.
    pub fn put(&self, owner: &str, files: &[(&str, &[u8])]) -> Result<bool> {
        if files.is_empty() || files.len() > 1024 {
            return Err(Error::new(abi::code::LIMIT));
        }
        let records: Vec<PackFile> = files
            .iter()
            .map(|(path, data)| PackFile {
                path: path.as_ptr(),
                path_len: path.len(),
                data: data.as_ptr(),
                data_len: data.len(),
            })
            .collect();
        // SAFETY: the paths, data and records are valid for the call; the table is version 1.
        let code = unsafe {
            (self.table.put)(owner.as_ptr(), owner.len(), records.as_ptr(), records.len())
        };
        settle(code)
    }

    pub fn remove(&self, owner: &str, path: &str) -> Result<()> {
        // SAFETY: as above.
        let code =
            unsafe { (self.table.remove)(owner.as_ptr(), owner.len(), path.as_ptr(), path.len()) };
        settle_unit(code)
    }

    /// Removes the owner's files (files managed by the icons service stay).
    pub fn clear(&self, owner: &str) -> Result<bool> {
        // SAFETY: as above.
        let code = unsafe { (self.table.clear)(owner.as_ptr(), owner.len()) };
        settle(code)
    }

    /// The current pack state, revision, size and hash.
    pub fn info(&self) -> Result<PackInfo> {
        let mut out = abi::PackInfo {
            size: std::mem::size_of::<abi::PackInfo>() as u32,
            state: 0,
            revision: 0,
            files: 0,
            bytes: 0,
            sha1: [0u8; 40],
        };
        // SAFETY: `out` is a writable `PackInfo` with its `size` set.
        let code = unsafe { (self.table.info)(&mut out) };
        if code != abi::code::OK {
            return Err(Error(code));
        }
        let sha1 = if out.state == abi::pack_info_state::READY {
            String::from_utf8_lossy(&out.sha1).into_owned()
        } else {
            String::new()
        };
        Ok(PackInfo {
            state: out.state,
            revision: out.revision,
            files: out.files,
            bytes: out.bytes,
            sha1,
        })
    }
}

//! `soulshale-ui-icons`: PNG images registered as bitmap-font glyphs of `<owner>:<font>`.

use crate::abi::UiIcons;
use crate::{Result, settle, settle_unit};

/// The character a registered icon got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconChar {
    pub codepoint: u32,
    pub ch: char,
    /// `false` when the icon was already registered with the same PNG and height.
    pub changed: bool,
}

#[derive(Clone, Copy)]
pub struct IconsService {
    table: &'static UiIcons,
}

impl IconsService {
    pub(crate) fn new(table: &'static UiIcons) -> IconsService {
        IconsService { table }
    }

    /// Registers a PNG (up to 256×256 and 64 KiB) as `name` in the font `<owner>:<font>`.
    /// `height` is 1..=64 GUI pixels. The same name keeps its code point.
    pub fn register(
        &self,
        owner: &str,
        font: &str,
        name: &str,
        png: &[u8],
        height: u32,
    ) -> Result<IconChar> {
        let mut cp = 0u32;
        // SAFETY: every pointer is valid for the call; `cp` is writable; the table is version 1.
        let code = unsafe {
            (self.table.register)(
                owner.as_ptr(),
                owner.len(),
                font.as_ptr(),
                font.len(),
                name.as_ptr(),
                name.len(),
                png.as_ptr(),
                png.len(),
                height,
                &mut cp,
            )
        };
        let changed = settle(code)?;
        let ch = char::from_u32(cp).unwrap_or('?');
        Ok(IconChar {
            codepoint: cp,
            ch,
            changed,
        })
    }

    /// Removes an icon (its texture and its provider in the font).
    pub fn remove(&self, owner: &str, font: &str, name: &str) -> Result<()> {
        // SAFETY: as above.
        let code = unsafe {
            (self.table.remove)(
                owner.as_ptr(),
                owner.len(),
                font.as_ptr(),
                font.len(),
                name.as_ptr(),
                name.len(),
            )
        };
        settle_unit(code)
    }

    /// Removes every icon and font file of the owner. `Ok(false)`: there were none.
    pub fn clear(&self, owner: &str) -> Result<bool> {
        // SAFETY: as above.
        let code = unsafe { (self.table.clear)(owner.as_ptr(), owner.len()) };
        settle(code)
    }
}

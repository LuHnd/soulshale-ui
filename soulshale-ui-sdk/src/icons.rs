//! `soulshale-ui-icons`: PNG images registered as bitmap-font glyphs of `<owner>:<font>`.

use crate::abi::{self, UiIcons};
use crate::{Error, Result, settle, settle_unit};

/// The character a registered icon got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconChar {
    pub codepoint: u32,
    pub ch: char,
    /// `false` when the icon was already registered with the same PNG, height and ascent.
    pub changed: bool,
}

#[derive(Clone, Copy)]
pub struct IconsService {
    table: &'static UiIcons,
    version: u32,
}

impl IconsService {
    pub(crate) fn new(table: &'static UiIcons, version: u32) -> IconsService {
        IconsService { table, version }
    }

    /// Registers a PNG (up to 256×256 and 64 KiB) as `name` in the font `<owner>:<font>`.
    /// `height` is 1..=64 GUI pixels; the ascent is `height - 1`. The same name keeps its code
    /// point.
    pub fn register(
        &self,
        owner: &str,
        font: &str,
        name: &str,
        png: &[u8],
        height: u32,
    ) -> Result<IconChar> {
        let mut cp = 0u32;
        // SAFETY: every pointer is valid for the call; `cp` is writable; the version 1 prefix
        // of the table is present in every table version.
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

    /// Registers a PNG with an explicit `ascent` (0..=64 GUI pixels from the baseline up to the
    /// glyph top). The default ascent is `height - 1`, which keeps tall glyphs above their line;
    /// a small ascent, e.g. `7`, puts the glyph top on the line top so that a tall background
    /// card hangs down across the lines below it. Needs `soulshale-ui-icons` version 2: on an
    /// older core this returns `code::DISABLED`.
    pub fn register_ascent(
        &self,
        owner: &str,
        font: &str,
        name: &str,
        png: &[u8],
        height: u32,
        ascent: u32,
    ) -> Result<IconChar> {
        if self.version < abi::ICONS_ASCENT_VERSION {
            return Err(Error::new(abi::code::DISABLED));
        }
        let mut cp = 0u32;
        // SAFETY: every pointer is valid for the call; `cp` is writable; the table is version 2
        // or newer, so it has `register_ascent`.
        let code = unsafe {
            (self.table.register_ascent)(
                owner.as_ptr(),
                owner.len(),
                font.as_ptr(),
                font.len(),
                name.as_ptr(),
                name.len(),
                png.as_ptr(),
                png.len(),
                height,
                ascent,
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

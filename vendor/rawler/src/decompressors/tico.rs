// SPDX-License-Identifier: LGPL-2.1
// Copyright 2026 RapidRAW contributors
//
// Nikon High Efficiency (HE / HE*) NEF decompressor.
//
//! These files store a single JPEG-XS (intoPIX TicoXS) codestream in the raw
//! strip, starting with `FF10 FF50 "CONTACT_INTOPIX_"`. rawler has no JPEG-XS
//! decoder for this RAW profile, so on Windows we drive the decoder that
//! ships with Nikon NX Studio (`Asteroid11.dll`, class
//! `CStratoDecodeTICORaw`) through its internal Strato stream/data-source
//! interfaces and hand back the reconstructed linear Bayer mosaic.
//!
//! Interface layout (from reverse engineering, see nxprobe project):
//!   object (0x28 bytes): [+0x00]=vtable, [+0x08]=release cb,
//!                        [+0x10]=wrapper stream, [+0x18]=data source
//!   wrapper stream: slot 4 (0x20) = Read(this, buf, len) -> 0
//!                   slot 12 (0x60) = GetSize(this, &mut u64) -> 0
//!   data source:    slot 4 (0x20) = GetWidth(this, &mut u32) -> 0
//!                   slot 5 (0x28) = GetHeight(this, &mut u32) -> 0
//!                   slot 45 (0x168) = Deliver(this, buf, rowbytes, dims{0,w,h}) -> 0
//!   Decode entry:   image base + 0x39EF10, returns 0 on success

use crate::pixarray::{Pix2D, PixU16};

/// Returns true when HE/HE* NEFs can be decoded on this machine.
pub fn available() -> bool {
  platform::available()
}

/// Decode a TicoXS codestream into a `width` x `height` u16 Bayer mosaic.
pub fn decompress(src: &[u8], width: usize, height: usize, dummy: bool) -> std::result::Result<PixU16, String> {
  if dummy {
    return Ok(Pix2D::new_uninit(width, height));
  }
  let mut out: PixU16 = Pix2D::new(width, height);
  if src.len() < 4 || src[0] != 0xFF || src[1] != 0x10 {
    return Err("NEF HE*: raw strip is not a JPEG-XS codestream".to_string());
  }
  platform::decode_into(src, width, height, out.pixels_mut())?;
  Ok(out)
}

#[cfg(windows)]
mod platform {
  use libloading::os::windows::Library;
  use std::panic::{AssertUnwindSafe, catch_unwind};
  use std::path::{Path, PathBuf};
  use std::sync::{Mutex, OnceLock};

  /// RVA of CStratoDecodeTICORaw::Decode (vtable slot 2, fn 0x39EF10)
  const RVA_DECODE: usize = 0x39EF10;
  /// RVA of the CStratoDecodeTICORaw vtable (0x881D20)
  const RVA_VTABLE: usize = 0x881D20;

  static ASTEROID11: OnceLock<Result<usize, String>> = OnceLock::new();
  /// The decoder spawns its own worker threads but global state inside the
  /// DLL is not documented; serialize decodes to be safe.
  static DECODE_LOCK: Mutex<()> = Mutex::new(());

  fn image_base() -> Result<usize, String> {
    ASTEROID11
      .get_or_init(|| {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(custom) = std::env::var("RAPIDRAW_ASTEROID11") {
          candidates.push(PathBuf::from(custom));
        }
        candidates.push(Path::new(r"C:\Program Files\Nikon\NXStudio").join("Asteroid11.dll"));
        candidates.push(Path::new(r"C:\Program Files\Nikon\NX Studio").join("Asteroid11.dll"));
        for path in &candidates {
          if path.is_file() {
            // Deliberately never unloaded: decoded vtables point into it.
            // SEARCH_DLL_LOAD_DIR is required so the DLL's own siblings
            // (Strato10.dll, zlib1.dll, ...) resolve from the NX Studio dir.
            let flags = libloading::os::windows::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
              | libloading::os::windows::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR;
            return unsafe { Library::load_with_flags(path, flags) }
              .map(|lib| lib.into_raw() as usize)
              .map_err(|e| format!("failed to load {}: {e}", path.display()));
          }
        }
        Err("Asteroid11.dll not found (Nikon NX Studio is required for HE/HE* NEF; set RAPIDRAW_ASTEROID11 to its path)".to_string())
      })
      .as_ref()
      .copied()
      .map_err(Clone::clone)
  }

  pub(super) fn available() -> bool {
    image_base().is_ok()
  }

  #[repr(C)]
  struct FakeStream {
    vtbl: *const usize,
    data: *const u8,
    size: u64,
    pos: u64,
  }

  #[repr(C)]
  struct FakeDataSource {
    vtbl: *const usize,
    width: u32,
    height: u32,
    delivered: Option<Vec<u16>>,
    error: Option<String>,
  }

  unsafe extern "C" fn stm_read(s: *mut FakeStream, buf: *mut u8, len: u64) -> u64 {
    let s = unsafe { &mut *s };
    let n = len.min(s.size - s.pos);
    unsafe { std::ptr::copy_nonoverlapping(s.data.add(s.pos as usize), buf, n as usize) };
    s.pos += n;
    0
  }

  unsafe extern "C" fn stm_size(s: *mut FakeStream, out: *mut u64) -> u64 {
    unsafe { *out = (*s).size };
    0
  }

  unsafe extern "C" fn ds_get_width(ds: *mut FakeDataSource, out: *mut u32) -> u64 {
    unsafe { *out = (*ds).width };
    0
  }

  unsafe extern "C" fn ds_get_height(ds: *mut FakeDataSource, out: *mut u32) -> u64 {
    unsafe { *out = (*ds).height };
    0
  }

  unsafe extern "C" fn ds_deliver(ds: *mut FakeDataSource, buf: *const u8, rowbytes: u32, dims: *const u32) -> u64 {
    let ds = unsafe { &mut *ds };
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
      // dims as u32s: {0, 0, w, h} (first qword is the strip index)
      let w = unsafe { *dims.add(2) } as *const () as usize;
      let h = unsafe { *dims.add(3) } as *const () as usize;
      if w != ds.width as usize || h != ds.height as usize {
        return Err(format!("dimension mismatch: delivered {w}x{h}"));
      }
      let rowbytes = rowbytes as *const () as usize;
      if rowbytes < w * 2 {
        return Err(format!("row pitch {rowbytes} too small"));
      }
      let mut image = vec![0u16; w * h];
      for (y, row) in image.chunks_exact_mut(w).enumerate() {
        let src_row = unsafe { buf.add(y * rowbytes) } as *const u16;
        unsafe { std::ptr::copy_nonoverlapping(src_row, row.as_mut_ptr(), w) };
      }
      ds.delivered = Some(image);
      Ok(())
    }));
    match result {
      Ok(Ok(())) => 0,
      Ok(Err(e)) => {
        ds.error = Some(e);
        1
      }
      Err(_) => {
        ds.error = Some("panic in deliver callback".to_string());
        2
      }
    }
  }

  unsafe extern "C" fn stub0() -> u64 {
    0
  }

  pub(super) fn decode_into(src: &[u8], width: usize, height: usize, out: &mut [u16]) -> Result<(), String> {
    let base = image_base()?;
    let _guard = DECODE_LOCK.lock().map_err(|_| "tico decode lock poisoned".to_string())?;

    let mut stm_vt = [stub0 as *const () as usize; 16];
    stm_vt[4] = stm_read as *const () as usize;
    stm_vt[12] = stm_size as *const () as usize;
    let mut ds_vt = [stub0 as *const () as usize; 64];
    ds_vt[4] = ds_get_width as *const () as usize;
    ds_vt[5] = ds_get_height as *const () as usize;
    ds_vt[45] = ds_deliver as *const () as usize;

    let mut stm = FakeStream {
      vtbl: stm_vt.as_ptr(),
      data: src.as_ptr(),
      size: src.len() as u64,
      pos: 0,
    };
    let mut ds = FakeDataSource {
      vtbl: ds_vt.as_ptr(),
      width: width as u32,
      height: height as u32,
      delivered: None,
      error: None,
    };

    let obj: [usize; 5] = [
      base + RVA_VTABLE,
      stub0 as usize,
      &mut stm as *mut FakeStream as usize,
      &mut ds as *mut FakeDataSource as usize,
      0,
    ];
    let decode: unsafe extern "C" fn(*const usize) -> u64 = unsafe { std::mem::transmute(base + RVA_DECODE) };
    let rc = unsafe { decode(obj.as_ptr()) };
    if let Some(e) = ds.error {
      return Err(format!("Asteroid11 TICO decode: {e}"));
    }
    if rc != 0 {
      return Err(format!("Asteroid11 TICO decode failed with code {rc}"));
    }
    let image = ds.delivered.ok_or_else(|| "Asteroid11 TICO decode delivered no image".to_string())?;
    if image.len() != out.len() {
      return Err(format!("Asteroid11 TICO decode size mismatch: {} vs {}", image.len(), out.len()));
    }
    out.copy_from_slice(&image);
    Ok(())
  }
}

#[cfg(not(windows))]
mod platform {
  pub(super) fn available() -> bool {
    false
  }

  pub(super) fn decode_into(_src: &[u8], _width: usize, _height: usize, _out: &mut [u16]) -> Result<(), String> {
    Err("NEF HE/HE* (JPEG-XS) decoding currently requires Windows with Nikon NX Studio installed".to_string())
  }
}

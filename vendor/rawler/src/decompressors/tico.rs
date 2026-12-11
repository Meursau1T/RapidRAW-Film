// SPDX-License-Identifier: LGPL-2.1
// Copyright 2026 RapidRAW contributors
//
// Nikon High Efficiency (HE / HE*) NEF decompressor.
//
//! These files store a single JPEG-XS (intoPIX TicoRAW) codestream in the raw
//! strip, starting with `FF10 FF50 "CONTACT_INTOPIX_"`. Decoding is handled by
//! the clean-room `ticoraw` crate (JPEG XS entropy coding and 5/3 wavelets
//! over four Star-Tetrix component planes), verified bit-exact against both
//! Nikon's own Asteroid11.dll decoder and Adobe DNG Converter 18.7.

use crate::pixarray::{Pix2D, PixU16};

/// Decode a TicoRAW codestream into a `width` x `height` u16 Bayer mosaic.
pub fn decompress(src: &[u8], width: usize, height: usize, dummy: bool) -> std::result::Result<PixU16, String> {
  if dummy {
    return Ok(Pix2D::new_uninit(width, height));
  }
  let img = ticoraw::decode_ticoraw(src).map_err(|e| e.to_string())?;
  if img.width != width || img.height != height {
    return Err(format!(
      "TicoRAW dimension mismatch: codestream {}x{}, raw IFD {}x{}",
      img.width, img.height, width, height
    ));
  }
  Ok(Pix2D::new_with(img.pixels, width, height))
}

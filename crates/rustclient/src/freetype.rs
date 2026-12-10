//! Light-hinted glyphs from the system FreeType, pixel-identical to Steam's
//! GameUI text. Unavailable platforms fall back to the portable rasterizer.

use std::path::Path;

/// 8-bit coverage and its offset from the pen position on the baseline.
pub struct Mask {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub fn light(_path: &Path, _glyph: u16, _em: u16) -> Option<Mask> {
    None
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub fn light(path: &Path, glyph: u16, em: u16) -> Option<Mask> {
    use libloading::Library;
    use std::ffi::{CString, c_char, c_int, c_long, c_uint, c_void};
    use std::os::unix::ffi::OsStrExt;

    type Handle = *mut c_void;

    /// FT_BitmapGlyphRec, up to the fields read here.
    #[repr(C)]
    struct BitmapGlyph {
        library: Handle,
        class: Handle,
        format: c_int,
        advance: [c_long; 2],
        left: c_int,
        top: c_int,
        rows: c_uint,
        width: c_uint,
        pitch: c_int,
        buffer: *const u8,
    }

    /// `offsetof(FT_FaceRec, glyph)` on LP64.
    const FACE_GLYPH_SLOT: usize = 152;
    const LOAD_TARGET_LIGHT: i32 = 1 << 16;

    // SAFETY: signatures and layouts follow FreeType 2's stable public ABI, and
    // every object is released before the library is unloaded.
    unsafe {
        let ft = Library::new("libfreetype.so.6").ok()?;
        let init = ft
            .get::<unsafe extern "C" fn(*mut Handle) -> c_int>(b"FT_Init_FreeType\0")
            .ok()?;
        let done = ft
            .get::<unsafe extern "C" fn(Handle) -> c_int>(b"FT_Done_FreeType\0")
            .ok()?;
        let new_face = ft
            .get::<unsafe extern "C" fn(Handle, *const c_char, c_long, *mut Handle) -> c_int>(
                b"FT_New_Face\0",
            )
            .ok()?;
        let set_size = ft
            .get::<unsafe extern "C" fn(Handle, c_uint, c_uint) -> c_int>(b"FT_Set_Pixel_Sizes\0")
            .ok()?;
        let load = ft
            .get::<unsafe extern "C" fn(Handle, c_uint, i32) -> c_int>(b"FT_Load_Glyph\0")
            .ok()?;
        let get = ft
            .get::<unsafe extern "C" fn(Handle, *mut Handle) -> c_int>(b"FT_Get_Glyph\0")
            .ok()?;
        let to_bitmap = ft
            .get::<unsafe extern "C" fn(*mut Handle, c_int, Handle, u8) -> c_int>(
                b"FT_Glyph_To_Bitmap\0",
            )
            .ok()?;
        let done_glyph = ft
            .get::<unsafe extern "C" fn(Handle)>(b"FT_Done_Glyph\0")
            .ok()?;

        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut library = std::ptr::null_mut();
        if init(&mut library) != 0 {
            return None;
        }
        let mask = (|| {
            let mut face = std::ptr::null_mut();
            if new_face(library, path.as_ptr(), 0, &mut face) != 0
                || set_size(face, 0, em.into()) != 0
                || load(face, glyph.into(), LOAD_TARGET_LIGHT) != 0
            {
                return None;
            }
            let slot = *face.cast::<u8>().add(FACE_GLYPH_SLOT).cast::<Handle>();
            let mut image = std::ptr::null_mut();
            if get(slot, &mut image) != 0 {
                return None;
            }
            // destroy = 1 replaces the outline glyph with the bitmap one.
            let mask = (to_bitmap(&mut image, 0, std::ptr::null_mut(), 1) == 0).then(|| {
                let bitmap = &*image.cast::<BitmapGlyph>();
                let coverage = (0..bitmap.rows as isize)
                    .flat_map(|row| {
                        std::slice::from_raw_parts(
                            bitmap.buffer.offset(row * bitmap.pitch as isize),
                            bitmap.width as usize,
                        )
                    })
                    .copied()
                    .collect();
                Mask {
                    left: bitmap.left,
                    top: bitmap.top,
                    width: bitmap.width,
                    height: bitmap.rows,
                    coverage,
                }
            });
            done_glyph(image);
            mask
        })();
        // Also releases the face.
        done(library);
        mask
    }
}

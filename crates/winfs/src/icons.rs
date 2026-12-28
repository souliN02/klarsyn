//! The pictures that Windows has for files.

use std::{io, path::Path, sync::Once};

use windows::{
    Win32::{
        Graphics::Gdi::{
            BI_BITFIELDS, BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
            DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HDC, ReleaseDC,
        },
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        UI::{
            Shell::{
                SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX,
                SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
    core::HSTRING,
};

use crate::shell::on_shell_thread;

/// The icon of this file, as a picture that browsers can show.
pub fn icon_of_file(file: &Path) -> io::Result<Vec<u8>> {
    icon(HSTRING::from(file), SHGFI_FLAGS::default())
}

/// The icon that Windows has for files with this extension. No file is opened for it.
pub fn icon_of_type(extension: &str) -> io::Result<Vec<u8>> {
    icon(
        HSTRING::from(format!("a.{extension}")),
        SHGFI_USEFILEATTRIBUTES,
    )
}

fn icon(file: HSTRING, flags: SHGFI_FLAGS) -> io::Result<Vec<u8>> {
    /// While Windows gets its pictures ready, everybody else who asks is told that there are none.
    static FIRST: Once = Once::new();
    on_shell_thread(move || {
        let mut info = SHFILEINFOW::default();
        let size = size_of::<SHFILEINFOW>() as u32;
        let flags = flags | SHGFI_ICON | SHGFI_LARGEICON;
        FIRST.call_once(|| {
            let flags = SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES;
            let mut info = SHFILEINFOW::default();
            let file = HSTRING::from("a.txt");
            // SAFETY: as below. Without SHGFI_ICON there is nothing to give back.
            unsafe { SHGetFileInfoW(&file, FILE_ATTRIBUTE_NORMAL, Some(&mut info), size, flags) };
        });
        // SAFETY: the name ends with a zero, and `info` has the size that the call is told.
        let found =
            unsafe { SHGetFileInfoW(&file, FILE_ATTRIBUTE_NORMAL, Some(&mut info), size, flags) };
        if found == 0 || info.hIcon.is_invalid() {
            return Err(io::Error::from(io::ErrorKind::NotFound).into());
        }
        let picture = picture(info.hIcon);
        // SAFETY: Windows made the icon for us, and nobody uses it after this.
        unsafe { DestroyIcon(info.hIcon)? };
        picture
    })
}

/// Copies an icon into a BMP file with see-through parts, which needs no library to write.
fn picture(icon: HICON) -> windows::core::Result<Vec<u8>> {
    let mut parts = ICONINFO::default();
    // SAFETY: the icon is alive, and `parts` is ours to fill in. Both pictures in it are ours to
    // delete, which is done right after they were read.
    unsafe {
        GetIconInfo(icon, &mut parts)?;
        let screen = GetDC(None);
        let copied = copy(screen, &parts);
        ReleaseDC(None, screen);
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
        copied
    }
}

fn copy(screen: HDC, parts: &ICONINFO) -> windows::core::Result<Vec<u8>> {
    let mut bitmap = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    // SAFETY: `bitmap` has the size that the call is told.
    let known = unsafe { GetObjectW(parts.hbmColor.into(), size, Some((&raw mut bitmap).cast())) };
    let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
    if known == 0 || !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    let mut colours = pixels(screen, parts.hbmColor, width, height)?;
    // Old icons say in a second picture which parts are see-through
    if colours.chunks(4).all(|pixel| pixel[3] == 0) {
        let mask = pixels(screen, parts.hbmMask, width, height)?;
        for (pixel, mask) in colours.chunks_mut(4).zip(mask.chunks(4)) {
            pixel[3] = if mask[0] == 0 { 255 } else { 0 };
        }
    }
    Ok(bmp(width as u32, height as u32, &colours))
}

/// Four bytes per pixel: blue, green, red and how solid it is. The lowest line comes first.
fn pixels(screen: HDC, from: HBITMAP, width: i32, height: i32) -> windows::core::Result<Vec<u8>> {
    let mut wanted = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0; (width * height * 4) as usize];
    let room = Some(pixels.as_mut_ptr().cast());
    // SAFETY: there is room for four bytes for every pixel that `wanted` asks for.
    let lines = unsafe {
        GetDIBits(
            screen,
            from,
            0,
            height as u32,
            room,
            &mut wanted,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidData).into());
    }
    Ok(pixels)
}

/// The fourth version of the header is the first one that says which byte is how solid a pixel is.
fn bmp(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    const HEADERS: u32 = 14 + 108;
    let mut file = b"BM".to_vec();
    let size = pixels.len() as u32;
    let planes_and_bits = 1 | 32 << 16;
    #[rustfmt::skip]
    let numbers = [
        HEADERS + size, 0, HEADERS,
        108, width, height, planes_and_bits, BI_BITFIELDS.0, size, 0, 0, 0, 0,
        0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000,
        0x7352_4742, // "sRGB"
    ];
    file.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
    file.resize(HEADERS as usize, 0);
    file.extend(pixels);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many pixels are solid, and how many there are.
    fn solid(picture: &[u8]) -> (usize, usize) {
        assert_eq!(&picture[..2], b"BM");
        let pixels = picture[122..].chunks(4);
        let all = pixels.len();
        (pixels.filter(|pixel| pixel[3] > 0).count(), all)
    }

    #[test]
    fn programs_and_unknown_types_have_a_picture() {
        let program = icon_of_file(Path::new(r"C:\Windows\explorer.exe")).unwrap();
        let unknown = icon_of_type("nobody-has-this-type").unwrap();
        for picture in [&program, &unknown] {
            let (solid, all) = solid(picture);
            assert!(
                all >= 32 * 32 && solid > all / 10 && solid < all,
                "{solid} of {all}"
            );
        }
        assert_ne!(program, unknown);
        assert!(icon_of_file(Path::new(r"C:\Windows\not there.exe")).is_err());
    }

    /// The first pictures of a program are asked for all at once, by many threads.
    #[test]
    fn the_first_pictures_are_there_when_many_ask_at_once() {
        let types = ["gitignore", "ini", "dll", "bin", "tmp", "dat", "sys", "cfg"];
        let missing = std::thread::scope(|scope| {
            let asked = types.map(|kind| scope.spawn(move || icon_of_type(kind).err()));
            asked.map(|asked| asked.join().unwrap())
        });
        assert!(missing.iter().all(Option::is_none), "{missing:?}");
    }
}

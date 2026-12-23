//! Icono y nombre que da Windows a cada tipo de archivo.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct FileType {
    /// Imagen PNG como dirección `data:`.
    pub icon: Option<String>,
    /// Por ejemplo, «Documento de texto».
    pub label: Option<String>,
}

pub use platform::file_type;

#[cfg(windows)]
mod platform {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use windows_sys::Win32::{
        Graphics::Gdi::{
            DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS, HBITMAP,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{
                SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    };

    use super::FileType;

    /// `extension` sin el punto; `None` para las carpetas. No hace falta que exista ningún archivo.
    pub fn file_type(extension: Option<&str>) -> FileType {
        let (name, attributes) = match extension {
            None => ("carpeta".to_owned(), FILE_ATTRIBUTE_DIRECTORY),
            Some("") => ("archivo".to_owned(), FILE_ATTRIBUTE_NORMAL),
            Some(extension) => (format!("a.{extension}"), FILE_ATTRIBUTE_NORMAL),
        };
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let flags = SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON | SHGFI_TYPENAME;
        // Los iconos los puede dar un componente COM de otro programa.
        let started = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0;
        let size = size_of::<SHFILEINFOW>() as u32;
        let found = unsafe { SHGetFileInfoW(name.as_ptr(), attributes, &mut info, size, flags) } != 0;
        let mut result = FileType::default();
        if found {
            let end = info.szTypeName.iter().position(|c| *c == 0).unwrap_or(0);
            result.label = Some(String::from_utf16_lossy(&info.szTypeName[..end])).filter(|l| !l.is_empty());
            if !info.hIcon.is_null() {
                result.icon = png(info.hIcon).map(|p| format!("data:image/png;base64,{}", STANDARD.encode(p)));
                unsafe { DestroyIcon(info.hIcon) };
            }
        }
        if started {
            unsafe { CoUninitialize() };
        }
        result
    }

    /// Los píxeles de un mapa de bits, en BGRA y de arriba abajo.
    fn pixels(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
        let mut shape: BITMAP = unsafe { std::mem::zeroed() };
        let size = size_of::<BITMAP>() as i32;
        if unsafe { GetObjectW(bitmap, size, (&raw mut shape).cast()) } == 0 {
            return None;
        }
        let (width, height) = (shape.bmWidth, shape.bmHeight);
        if !(1..=1024).contains(&width) || !(1..=2048).contains(&height) {
            return None;
        }
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { std::mem::zeroed() }
        };
        let mut data = vec![0u8; (width * height * 4) as usize];
        let lines = unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let lines =
                GetDIBits(screen, bitmap, 0, height as u32, data.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            ReleaseDC(std::ptr::null_mut(), screen);
            lines
        };
        (lines == height).then_some((width as u32, height as u32, data))
    }

    fn png(icon: HICON) -> Option<Vec<u8>> {
        let mut parts: ICONINFO = unsafe { std::mem::zeroed() };
        if unsafe { GetIconInfo(icon, &mut parts) } == 0 {
            return None;
        }
        let color = if parts.hbmColor.is_null() { None } else { pixels(parts.hbmColor) };
        let mask = pixels(parts.hbmMask);
        unsafe {
            DeleteObject(parts.hbmMask);
            if !parts.hbmColor.is_null() {
                DeleteObject(parts.hbmColor);
            }
        }
        let (width, height, mut data) = color?;
        // Los iconos antiguos no traen transparencia propia, sino una máscara aparte.
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            let mask = mask.map(|(_, _, m)| m).filter(|m| m.len() >= data.len());
            for (i, pixel) in data.chunks_exact_mut(4).enumerate() {
                let hidden = mask.as_ref().is_some_and(|m| m[i * 4] != 0);
                pixel[3] = if hidden { 0 } else { 255 };
            }
        }
        for pixel in data.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().ok()?.write_image_data(&data).ok()?;
        Some(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn gives_an_icon_and_a_name_to_each_type() {
            for extension in [None, Some(""), Some("txt"), Some("exe"), Some("no-existe")] {
                let found = file_type(extension);
                println!("{extension:?}: {:?}, {}", found.label, found.icon.as_ref().map_or(0, String::len));
                assert!(found.label.is_some(), "{extension:?}");
                let icon = found.icon.unwrap();
                let bytes = STANDARD.decode(icon.trim_start_matches("data:image/png;base64,")).unwrap();
                let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
                let mut data = vec![0; reader.output_buffer_size().unwrap()];
                reader.next_frame(&mut data).unwrap();
                // Ni vacío ni un cuadrado macizo.
                let visible = data.chunks_exact(4).filter(|p| p[3] > 0).count();
                assert!(visible > 50 && visible < data.len() / 4, "{extension:?}: {visible}");
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn file_type(_extension: Option<&str>) -> super::FileType {
        super::FileType::default()
    }
}

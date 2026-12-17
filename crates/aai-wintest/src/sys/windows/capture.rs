//! GDI capture: `PrintWindow` for windows, `BitBlt` for screen regions.

use super::{DpiScope, hwnd, last_err, win_err, window::window_info};
use crate::capture::Image;
use crate::error::{Result, WinTestError};
use crate::types::{Rect, WindowHandle};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};

/// Ask DWM for the window's composed content (Direct3D/DirectComposition
/// surfaces included) instead of sending WM_PRINT. Windows 8.1+.
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// Refuse absurd sizes rather than allocate gigabytes.
const MAX_SIDE: i32 = 16_384;

/// A 32-bit top-down DIB selected into a memory DC; everything is released on drop.
struct Canvas {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Result<Self> {
        if width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(WinTestError::Image(format!(
                "cannot capture a {width}x{height} area"
            )));
        }
        // SAFETY: GetDC(None) returns the screen DC, released in `drop`.
        let screen = unsafe { GetDC(None) };
        if screen.is_invalid() {
            return Err(last_err("GetDC"));
        }
        // SAFETY: `screen` is a valid DC; the new DC is deleted in `drop`.
        let memory = unsafe { CreateCompatibleDC(Some(screen)) };
        if memory.is_invalid() {
            // SAFETY: releases the DC obtained above.
            unsafe { ReleaseDC(None, screen) };
            return Err(last_err("CreateCompatibleDC"));
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // negative = top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a 32-bit RGB bitmap and outlives the call;
        // `bits` receives a pointer to memory owned by the bitmap.
        let created =
            unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) };
        let bitmap = match created {
            Ok(b) if !bits.is_null() => b,
            other => {
                // SAFETY: releases the two DCs obtained above.
                unsafe {
                    let _ = DeleteDC(memory);
                    ReleaseDC(None, screen);
                }
                return Err(match other {
                    Err(e) => win_err("CreateDIBSection", e),
                    Ok(_) => {
                        WinTestError::Image("CreateDIBSection returned no pixel memory".into())
                    }
                });
            }
        };
        // SAFETY: both objects are valid; the previous selection is restored in `drop`.
        let previous = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
        Ok(Self {
            screen,
            memory,
            bitmap,
            previous,
            bits: bits.cast(),
            width,
            height,
        })
    }

    /// Copy the pixels out as opaque RGBA.
    fn into_image(self) -> Result<Image> {
        // SAFETY: flushes pending GDI drawing so the DIB memory is current.
        let _ = unsafe { GdiFlush() };
        let len = self.width as usize * self.height as usize * 4;
        // SAFETY: the DIB section owns exactly width*height 32-bit pixels at
        // `bits`, and stays alive until `self` is dropped at the end of this
        // function, after the copy.
        let bgra = unsafe { std::slice::from_raw_parts(self.bits, len) };
        let mut rgba = Vec::with_capacity(len);
        for px in bgra.as_chunks::<4>().0 {
            // GDI leaves the fourth byte undefined; screenshots are opaque.
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        Image::from_rgba(self.width as u32, self.height as u32, rgba)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: undoes, in reverse order, exactly what `new` set up; each
        // object is valid and released once.
        unsafe {
            SelectObject(self.memory, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory);
            ReleaseDC(None, self.screen);
        }
    }
}

pub(crate) fn capture_window(window: WindowHandle) -> Result<Image> {
    let _dpi = DpiScope::enter();
    let info = window_info(window)?
        .ok_or_else(|| WinTestError::NotFound(format!("window {:#x}", window.0)))?;
    if info.minimized {
        return Err(WinTestError::Image(
            "the window is minimised and cannot be captured without restoring it (which would disturb the desktop)".into(),
        ));
    }
    let canvas = Canvas::new(info.bounds.width(), info.bounds.height())?;
    // SAFETY: valid window handle value and a memory DC with a bitmap of the
    // window's size selected into it.
    if !unsafe { PrintWindow(hwnd(window), canvas.memory, PW_RENDERFULLCONTENT) }.as_bool() {
        return Err(WinTestError::Image(
            "PrintWindow refused to render the window (protected, elevated or destroyed)".into(),
        ));
    }
    canvas.into_image()
}

pub(crate) fn capture_screen(area: Rect) -> Result<Image> {
    let _dpi = DpiScope::enter();
    let canvas = Canvas::new(area.width(), area.height())?;
    // SAFETY: both DCs are valid for the call and the destination bitmap has
    // exactly the requested size.
    unsafe {
        BitBlt(
            canvas.memory,
            0,
            0,
            canvas.width,
            canvas.height,
            Some(canvas.screen),
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(|e| win_err("BitBlt", e))?;
    canvas.into_image()
}

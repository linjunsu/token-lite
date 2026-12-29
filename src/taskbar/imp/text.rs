//! Text on the strips and the card, set by DirectWrite like the clock next to them. GDI+ fits every
//! stroke to whole pixels, which at these sizes leaves some strokes of a Chinese character twice as
//! heavy as the others.

use super::RectF;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{GdiFlush, HDC};

#[derive(Clone, Copy)]
pub struct Face {
    pub px: f32,
    pub bold: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One line of text, centred in the height of `at`.
pub struct Line {
    pub text: String,
    pub face: Face,
    /// ARGB
    pub color: u32,
    pub at: RectF,
    pub align: Align,
}

struct Painter {
    target: ID2D1DCRenderTarget,
    write: IDWriteFactory,
    formats: RefCell<HashMap<(u32, bool), IDWriteTextFormat>>,
}

thread_local! {
    /// Made on first use and thrown away after an error, to start afresh the next time.
    static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
}

fn with_painter<T>(f: impl FnOnce(&Painter) -> Result<T>) -> Result<T> {
    PAINTER.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Some(Painter::new()?);
        }
        let done = slot.as_ref().map_or_else(|| Err(windows::core::Error::empty()), f);
        if done.is_err() {
            *slot = None;
        }
        done
    })
}

impl Painter {
    fn new() -> Result<Self> {
        unsafe {
            let draw: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            // In software: a few words now and then are not worth a graphics device.
            let target = draw.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self {
                target,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                formats: RefCell::default(),
            })
        }
    }

    fn format(&self, face: Face) -> Result<IDWriteTextFormat> {
        let key = (face.px.to_bits(), face.bold);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let weight = if face.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let format = unsafe {
            let f = self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                face.px,
                w!("zh-CN"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            // A fixed baseline: Chinese characters come from another font with taller lines, and
            // would otherwise sit at another height than a line of plain digits.
            let height = face.px * 1.4;
            f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, height, height * 0.5 + face.px * 0.36)?;
            f
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }
}

/// Width of `text` in whole px, rounded up.
pub fn width(text: &str, face: Face) -> f32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    with_painter(|p| unsafe {
        let layout = p.write.CreateTextLayout(&wide, &p.format(face)?, 4000.0, 200.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut m)?;
        Ok(m.widthIncludingTrailingWhitespace.ceil())
    })
    .unwrap_or(0.0)
}

pub struct Frame<'a>(&'a Painter);

impl Frame<'_> {
    fn brush(&self, argb: u32) -> Result<ID2D1SolidColorBrush> {
        let part = |shift: u32| (argb >> shift & 0xff) as f32 / 255.0;
        let color = D2D1_COLOR_F { r: part(16), g: part(8), b: part(0), a: part(24) };
        unsafe { self.0.target.CreateSolidColorBrush(&color, None) }
    }

    pub fn round_rect(&self, at: RectF, radius: f32, argb: u32) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT { rect: d2d(at), radiusX: radius, radiusY: radius };
        unsafe { self.0.target.FillRoundedRectangle(&shape, &self.brush(argb)?) };
        Ok(())
    }

    pub fn line(&self, line: &Line) -> Result<()> {
        let format = self.0.format(line.face)?;
        let wide: Vec<u16> = line.text.encode_utf16().collect();
        unsafe {
            format.SetTextAlignment(match line.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            self.0.target.DrawText(
                &wide,
                &format,
                &d2d(line.at),
                &self.brush(line.color)?,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}

fn d2d(at: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: at.x, top: at.y, right: at.x + at.w, bottom: at.y + at.h }
}

/// Draws on top of what is in the bitmap selected into `dc`, `size` px large.
pub fn draw(dc: isize, size: (i32, i32), paint: impl FnOnce(&Frame) -> Result<()>) -> Result<()> {
    with_painter(|p| unsafe {
        let all = RECT { left: 0, top: 0, right: size.0, bottom: size.1 };
        p.target.BindDC(HDC(dc as *mut _), &all)?;
        p.target.BeginDraw();
        let painted = paint(&Frame(p));
        p.target.EndDraw(None, None)?;
        let _ = GdiFlush();
        painted
    })
}

//! Direct2D drawing primitives on a premultiplied 32-bit DIB, presented with
//! `UpdateLayeredWindow`. All `DrawCtx` coordinates are DIPs.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, COLORREF, D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry, ID2D1GeometrySink, ID2D1Layer,
    ID2D1PathGeometry, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
    D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_PROPERTIES,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory2, IDWriteFontCollection, IDWriteFontFallback,
    IDWriteTextFormat, IDWriteTextFormat1, DWRITE_FACTORY_TYPE_SHARED, DWRITE_UNICODE_RANGE,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub type Rect = D2D_RECT_F;
pub type Color = D2D1_COLOR_F;

pub const WEIGHT_LIGHT: u16 = 300;
pub const WEIGHT_REGULAR: u16 = 400;
pub const WEIGHT_MEDIUM: u16 = 500;
pub const WEIGHT_SEMIBOLD: u16 = 600;
pub const WEIGHT_BOLD: u16 = 700;

/// How small a pressed button gets.
pub const PRESS_SCALE: f32 = 0.94;

/// The scale for something drawn in `r` while the button is down at
/// `press`, `k` of the way in (1 = fully pressed; a little below 0 while
/// it springs back, so it overshoots past full size).
pub fn press_scale_for(press: Option<(f32, f32)>, k: f32, r: Rect) -> f32 {
    match press {
        Some((x, y)) if x >= r.left && x < r.right && y >= r.top && y < r.bottom => 1.0 - (1.0 - PRESS_SCALE) * k,
        _ => 1.0,
    }
}

/// Scale by `s` about (`cx`, `cy`), then move by (`dx`, `dy`).
pub fn scale_about(cx: f32, cy: f32, s: f32, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { M11: s, M22: s, M31: cx - s * cx + dx, M32: cy - s * cy + dy, ..IDENTITY }
}

/// `0xRRGGBB` plus alpha 0..1.
pub const fn rgb(hex: u32, a: f32) -> Color {
    Color {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a,
    }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { left: x, top: y, right: x + w, bottom: y + h }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Every render target ever created gets a distinct generation, so device
/// resources made against an older target can be detected as stale.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// A device bitmap (premultiplied BGRA). Must be recreated when
/// `is_valid` turns false (the render target was recreated).
pub struct Bitmap {
    bmp: windows::Win32::Graphics::Direct2D::ID2D1Bitmap,
    generation: u64,
    w: u32,
    h: u32,
}

impl Bitmap {
    pub fn is_valid(&self, ctx: &DrawCtx) -> bool {
        self.generation == ctx.r.generation
    }
}

pub struct Renderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    /// Round joins/caps, for softening polygon corners.
    round_stroke: Option<ID2D1StrokeStyle>,
    generation: u64,
    memdc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    w_px: u32,
    h_px: u32,
    scale: f32,
    text_family: HSTRING,
    display_family: HSTRING,
    /// Sends Chinese and Japanese to the CJK font (None = system default).
    fallback: Option<IDWriteFontFallback>,
    formats: HashMap<(u32, u16), IDWriteTextFormat>,
    layers: usize,
    /// Everything is drawn this far down, DIPs (`DrawCtx::set_offset_y`).
    offset_y: f32,
    /// The current sideways shift (`push_translate`).
    dx: f32,
    /// Where the button is down (window DIPs) and how far it has gone in.
    press: Option<(f32, f32)>,
    press_k: f32,
}

impl Renderer {
    pub fn new(w_px: u32, h_px: u32, dpi_scale: f32) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (text_family, display_family) = pick_families(&dwrite);
            let fallback = cjk_fallback(&dwrite);
            let round_stroke = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 1.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                    },
                    None,
                )
                .ok();

            let memdc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w_px as i32,
                    biHeight: -(h_px as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let dib = match CreateDIBSection(memdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(d) => d,
                Err(e) => {
                    let _ = DeleteDC(memdc);
                    return Err(e);
                }
            };
            let old_obj = SelectObject(memdc, dib);
            let (rt, brush) = match create_target(&factory, memdc, w_px, h_px, dpi_scale) {
                Ok(v) => v,
                Err(e) => {
                    SelectObject(memdc, old_obj);
                    let _ = DeleteObject(dib);
                    let _ = DeleteDC(memdc);
                    return Err(e);
                }
            };
            Ok(Renderer {
                factory,
                dwrite,
                rt,
                brush,
                round_stroke,
                generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
                memdc,
                dib,
                old_obj,
                w_px,
                h_px,
                scale: dpi_scale,
                text_family,
                display_family,
                fallback,
                formats: HashMap::new(),
                layers: 0,
                offset_y: 0.0,
                dx: 0.0,
                press: None,
                press_k: 0.0,
            })
        }
    }

    /// Start a frame: binds the DIB, begins drawing and clears to transparent.
    pub fn begin(&mut self) -> DrawCtx<'_> {
        unsafe {
            let rc = RECT { left: 0, top: 0, right: self.w_px as i32, bottom: self.h_px as i32 };
            // BindDC only fails on invalid arguments; EndDraw reports real errors.
            let _ = self.rt.BindDC(self.memdc, &rc);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
        self.layers = 0;
        self.offset_y = 0.0;
        self.dx = 0.0;
        unsafe { self.rt.SetTransform(&IDENTITY) };
        DrawCtx { r: self }
    }

    /// Finish the frame and push it to the layered window at screen (x, y) px.
    /// On `D2DERR_RECREATE_TARGET` the target is rebuilt (bitmaps go stale)
    /// and the error is returned so the caller can redraw.
    pub fn present(&mut self, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        unsafe {
            while self.layers > 0 {
                self.rt.PopLayer();
                self.layers -= 1;
            }
            if let Err(e) = self.rt.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    let (rt, brush) =
                        create_target(&self.factory, self.memdc, self.w_px, self.h_px, self.scale)?;
                    self.rt = rt;
                    self.brush = brush;
                    self.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
                }
                return Err(e);
            }
            let dst = POINT { x, y };
            let src = POINT { x: 0, y: 0 };
            let size = SIZE { cx: self.w_px as i32, cy: self.h_px as i32 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                self.memdc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    fn format(&mut self, size: f32, weight: u16) -> Option<IDWriteTextFormat> {
        let key = ((size * 100.0).round() as u32, weight);
        if let Some(f) = self.formats.get(&key) {
            return Some(f.clone());
        }
        let family = if size >= 24.0 { &self.display_family } else { &self.text_family };
        let make = |fam: &HSTRING| unsafe {
            self.dwrite.CreateTextFormat(
                fam,
                None,
                DWRITE_FONT_WEIGHT(weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-tw"),
            )
        };
        let fmt = make(family).or_else(|_| make(&HSTRING::from("Segoe UI"))).ok()?;
        unsafe {
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trim, &sign);
            }
            if let (Some(fb), Ok(f1)) = (&self.fallback, fmt.cast::<IDWriteTextFormat1>()) {
                let _ = f1.SetFontFallback(fb);
            }
        }
        self.formats.insert(key, fmt.clone());
        Some(fmt)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memdc, self.old_obj);
            let _ = DeleteObject(self.dib);
            let _ = DeleteDC(self.memdc);
        }
    }
}

fn create_target(
    factory: &ID2D1Factory,
    memdc: HDC,
    w_px: u32,
    h_px: u32,
    scale: f32,
) -> Result<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)> {
    unsafe {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 0.0,
            dpiY: 0.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = factory.CreateDCRenderTarget(&props)?;
        let rc = RECT { left: 0, top: 0, right: w_px as i32, bottom: h_px as i32 };
        rt.BindDC(memdc, &rc)?;
        // Draw in DIPs: 1 DIP = scale px.
        rt.SetDpi(96.0 * scale, 96.0 * scale);
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = rt.CreateSolidColorBrush(&rgb(0xFFFFFF, 1.0), None)?;
        Ok((rt, brush))
    }
}

/// Preferred font for Chinese and Japanese text (lyrics, titles); Latin
/// text keeps Segoe UI Variable.
const CJK_FAMILY: PCWSTR = w!("Noto Sans TC");

/// Code points drawn with `CJK_FAMILY`: CJK radicals and punctuation, kana,
/// bopomofo, CJK ideographs (incl. extensions), compatibility ideographs and
/// full-width forms.
const CJK_RANGES: &[(u32, u32)] = &[
    (0x2E80, 0x2FDF),
    (0x3000, 0x31FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xF900, 0xFAFF),
    (0xFE30, 0xFE4F),
    (0xFF00, 0xFFEF),
    (0x20000, 0x3134F),
];

fn has_family(dwrite: &IDWriteFactory, name: PCWSTR) -> bool {
    unsafe {
        let mut coll = None;
        if dwrite.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let (mut idx, mut exists) = (0u32, BOOL(0));
        coll.FindFamilyName(name, &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

/// Font fallback that maps `CJK_RANGES` to `CJK_FAMILY`, then the system's
/// own fallback. None when the font is missing or the OS is too old.
fn cjk_fallback(dwrite: &IDWriteFactory) -> Option<IDWriteFontFallback> {
    if !has_family(dwrite, CJK_FAMILY) {
        return None;
    }
    unsafe {
        let f2: IDWriteFactory2 = dwrite.cast().ok()?;
        let b = f2.CreateFontFallbackBuilder().ok()?;
        let ranges: Vec<DWRITE_UNICODE_RANGE> =
            CJK_RANGES.iter().map(|&(first, last)| DWRITE_UNICODE_RANGE { first, last }).collect();
        b.AddMapping(&ranges, &[CJK_FAMILY.as_ptr()], None::<&IDWriteFontCollection>, PCWSTR::null(), PCWSTR::null(), 1.0)
            .ok()?;
        b.AddMappings(&f2.GetSystemFontFallback().ok()?).ok()?;
        b.CreateFontFallback().ok()
    }
}

/// Prefer Segoe UI Variable (Text for body, Display for large sizes); fall
/// back to Segoe UI when it isn't installed.
fn pick_families(dwrite: &IDWriteFactory) -> (HSTRING, HSTRING) {
    let has = |name: PCWSTR| has_family(dwrite, name);
    let fallback = HSTRING::from("Segoe UI");
    let text = if has(w!("Segoe UI Variable Text")) {
        HSTRING::from("Segoe UI Variable Text")
    } else {
        fallback.clone()
    };
    let display = if has(w!("Segoe UI Variable Display")) {
        HSTRING::from("Segoe UI Variable Display")
    } else {
        text.clone()
    };
    (text, display)
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let max = ((r.right - r.left).min(r.bottom - r.top) / 2.0).max(0.0);
    let rad = radius.clamp(0.0, max);
    D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }
}

/// The island outline, `w` x `h` at `x` from y = 0. As a notch it is flush
/// with the top edge: bottom corners of radius `r`, and concave flares of
/// radius `flare` that curve the sides out into the top edge. As a capsule
/// all four corners have radius `r` and `flare` is unused.
#[derive(Clone, Copy, Debug)]
pub struct Island {
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub flare: f32,
    pub capsule: bool,
}

fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

/// Quarter arc of radius `rad` to `to`; a straight line when it is tiny.
fn arc_to(sink: &ID2D1GeometrySink, to: D2D_POINT_2F, rad: f32, dir: D2D1_SWEEP_DIRECTION) {
    unsafe {
        if rad < 0.01 {
            sink.AddLine(to);
        } else {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: to,
                size: D2D_SIZE_F { width: rad, height: rad },
                rotationAngle: 0.0,
                sweepDirection: dir,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        }
    }
}

const INFINITE: Rect = Rect { left: -f32::MAX, top: -f32::MAX, right: f32::MAX, bottom: f32::MAX };
const IDENTITY: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };

/// One frame's drawing surface, in DIPs.
pub struct DrawCtx<'a> {
    r: &'a mut Renderer,
}

impl DrawCtx<'_> {
    fn set_brush(&self, color: Color, alpha: f32) {
        let c = Color { a: (color.a * alpha).clamp(0.0, 1.0), ..color };
        unsafe { self.r.brush.SetColor(&c) };
    }

    pub fn fill_pill(&mut self, r: Rect, radius: f32, color: Color, alpha: f32) {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        self.set_brush(color, alpha);
        unsafe { self.r.rt.FillRoundedRectangle(&rounded(r, radius), &self.r.brush) };
    }

    /// Stroke drawn fully inside `r` (inset by half the stroke width).
    pub fn stroke_pill(&mut self, r: Rect, radius: f32, width: f32, color: Color, alpha: f32) {
        let i = width / 2.0;
        let inner = Rect { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
        if inner.right <= inner.left || inner.bottom <= inner.top {
            return;
        }
        self.set_brush(color, alpha);
        unsafe {
            self.r.rt.DrawRoundedRectangle(&rounded(inner, radius - i), &self.r.brush, width, None)
        };
    }

    /// The island outline as a path. `closed` adds the notch's top edge (for
    /// fills and clips); open, it is the visible rim only (for strokes). A
    /// capsule is always closed and spans `top..h`.
    fn island_path(&self, s: Island, closed: bool, top: f32) -> Option<ID2D1PathGeometry> {
        if s.w <= 0.0 || s.h <= top {
            return None;
        }
        if s.capsule {
            let r = Rect { left: s.x, top, right: s.x + s.w, bottom: s.h };
            let rr = rounded(r, s.r);
            unsafe {
                let path = self.r.factory.CreatePathGeometry().ok()?;
                let sink = path.Open().ok()?;
                let (l, t, rt, b, k) = (r.left, r.top, r.right, r.bottom, rr.radiusX);
                const CW: D2D1_SWEEP_DIRECTION = D2D1_SWEEP_DIRECTION_CLOCKWISE;
                sink.BeginFigure(pt(l + k, t), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(pt(rt - k, t));
                arc_to(&sink, pt(rt, t + k), k, CW);
                sink.AddLine(pt(rt, b - k));
                arc_to(&sink, pt(rt - k, b), k, CW);
                sink.AddLine(pt(l + k, b));
                arc_to(&sink, pt(l, b - k), k, CW);
                sink.AddLine(pt(l, t + k));
                arc_to(&sink, pt(l + k, t), k, CW);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close().ok()?;
                return Some(path);
            }
        }
        let (x, w, h, r, f) = (s.x, s.w, s.h, s.r, s.flare);
        const CW: D2D1_SWEEP_DIRECTION = D2D1_SWEEP_DIRECTION_CLOCKWISE;
        const CCW: D2D1_SWEEP_DIRECTION = D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE;
        unsafe {
            let path = self.r.factory.CreatePathGeometry().ok()?;
            let sink = path.Open().ok()?;
            sink.BeginFigure(pt(x - f, 0.0), D2D1_FIGURE_BEGIN_FILLED);
            arc_to(&sink, pt(x, f), f, CW); // left flare (concave)
            sink.AddLine(pt(x, h - r));
            arc_to(&sink, pt(x + r, h), r, CCW); // bottom-left corner
            sink.AddLine(pt(x + w - r, h));
            arc_to(&sink, pt(x + w, h - r), r, CCW); // bottom-right corner
            sink.AddLine(pt(x + w, f));
            arc_to(&sink, pt(x + w + f, 0.0), f, CW); // right flare (concave)
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close().ok()?;
            Some(path)
        }
    }

    pub fn fill_island(&mut self, s: Island, color: Color, alpha: f32) {
        let Some(geo) = self.island_path(s, true, 0.0) else { return };
        self.set_brush(color, alpha);
        unsafe { self.r.rt.FillGeometry(&geo, &self.r.brush, None) };
    }

    /// The rim (a notch's top edge is open; a capsule's is a full loop),
    /// drawn just inside the outline.
    pub fn stroke_island(&mut self, s: Island, width: f32, color: Color, alpha: f32) {
        let i = width / 2.0;
        let inner = Island { x: s.x + i, w: s.w - width, h: s.h - i, r: (s.r - i).max(0.0), flare: s.flare + i, ..s };
        let top = if s.capsule { i } else { 0.0 };
        let Some(geo) = self.island_path(inner, false, top) else { return };
        self.set_brush(color, alpha);
        unsafe { self.r.rt.DrawGeometry(&geo, &self.r.brush, width, None) };
    }

    /// Everything until the matching `pop` is clipped to the island.
    pub fn push_clip_island(&mut self, s: Island) {
        match self.island_path(s, true, 0.0) {
            Some(g) => self.push_layer(Some(g.cast().expect("path is a geometry")), 1.0),
            None => self.push_layer(None, 1.0),
        }
    }

    /// Everything until the matching `pop` is clipped to `r`.
    pub fn push_clip_rect(&mut self, r: Rect) {
        let g = unsafe { self.r.factory.CreateRectangleGeometry(&r) }.ok();
        self.push_layer(g.map(|g| g.cast().expect("rectangle is a geometry")), 1.0);
    }

    /// Single line, vertically centred in `r`, ellipsis-trimmed. Returns the
    /// laid-out width in DIPs (0 when nothing was drawn).
    pub fn text(&mut self, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: Align) -> f32 {
        let Some(fmt) = self.r.format(size, weight) else { return 0.0 };
        let wide: Vec<u16> = s.encode_utf16().collect();
        let (w, h) = ((r.right - r.left).max(0.0), (r.bottom - r.top).max(0.0));
        unsafe {
            let Ok(layout) = self.r.dwrite.CreateTextLayout(&wide, &fmt, w, h) else { return 0.0 };
            let a: DWRITE_TEXT_ALIGNMENT = match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = layout.SetTextAlignment(a);
            self.set_brush(color, 1.0);
            self.r.rt.DrawTextLayout(
                D2D_POINT_2F { x: r.left, y: r.top },
                &layout,
                &self.r.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() { m.width } else { 0.0 }
        }
    }

    /// Wrapped onto as many lines as fit in `r`, from its top left; the
    /// last line that fits ends in an ellipsis when the text runs on.
    pub fn text_wrap(&mut self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        let Some(fmt) = self.r.format(size, weight) else { return };
        let wide: Vec<u16> = s.encode_utf16().collect();
        let (w, h) = ((r.right - r.left).max(0.0), (r.bottom - r.top).max(0.0));
        unsafe {
            let Ok(layout) = self.r.dwrite.CreateTextLayout(&wide, &fmt, w, h) else { return };
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            self.set_brush(color, 1.0);
            self.r.rt.DrawTextLayout(
                D2D_POINT_2F { x: r.left, y: r.top },
                &layout,
                &self.r.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    /// Natural single-line width of `s` in DIPs.
    pub fn measure(&mut self, s: &str, size: f32, weight: u16) -> f32 {
        let Some(fmt) = self.r.format(size, weight) else { return 0.0 };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self.r.dwrite.CreateTextLayout(&wide, &fmt, 10_000.0, 1_000.0) else {
                return 0.0;
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { 0.0 }
        }
    }

    /// Fill the closed polygon `pts`. `round > 0` softens the corners by
    /// also stroking the outline with round joins, which grows the shape
    /// by `round` on every side. With `round > 0` use an opaque color: fill
    /// and stroke overlap, so translucent colors would double up.
    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], round: f32, color: Color, alpha: f32) {
        let Some((&(x0, y0), rest)) = pts.split_first() else { return };
        let rt = &self.r.rt;
        let geo = unsafe {
            let Ok(path) = self.r.factory.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(D2D_POINT_2F { x: x0, y: y0 }, D2D1_FIGURE_BEGIN_FILLED);
            let rest: Vec<D2D_POINT_2F> = rest.iter().map(|&(x, y)| D2D_POINT_2F { x, y }).collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
            path
        };
        self.set_brush(color, alpha);
        unsafe {
            rt.FillGeometry(&geo, &self.r.brush, None);
            if round > 0.0 {
                rt.DrawGeometry(&geo, &self.r.brush, 2.0 * round, self.r.round_stroke.as_ref());
            }
        }
    }

    /// Stroke an open polyline with round caps and joins.
    pub fn stroke_polyline(&mut self, pts: &[(f32, f32)], width: f32, color: Color, alpha: f32) {
        let Some((&(x0, y0), rest)) = pts.split_first() else { return };
        let rt = &self.r.rt;
        let geo = unsafe {
            let Ok(path) = self.r.factory.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(D2D_POINT_2F { x: x0, y: y0 }, D2D1_FIGURE_BEGIN_FILLED);
            let rest: Vec<D2D_POINT_2F> = rest.iter().map(|&(x, y)| D2D_POINT_2F { x, y }).collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            path
        };
        self.set_brush(color, alpha);
        unsafe { rt.DrawGeometry(&geo, &self.r.brush, width, self.r.round_stroke.as_ref()) };
    }

    /// Upload premultiplied BGRA pixels as a device bitmap for this target.
    pub fn bitmap_from_bgra(&mut self, bgra: &[u8], w: u32, h: u32) -> Result<Bitmap> {
        if w == 0 || h == 0 || bgra.len() < (w as usize) * (h as usize) * 4 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bmp = unsafe {
            self.r.rt.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                Some(bgra.as_ptr().cast()),
                w * 4,
                &props,
            )?
        };
        Ok(Bitmap { bmp, generation: self.r.generation, w, h })
    }

    /// Draw `bmp` stretched to `r`, clipped to a rounded rect. Stale bitmaps
    /// (from an older render target) are skipped.
    pub fn image(&mut self, bmp: &Bitmap, r: Rect, radius: f32) {
        if !bmp.is_valid(self) || r.right <= r.left || r.bottom <= r.top {
            return;
        }
        unsafe {
            let Ok(brush) = self.r.rt.CreateBitmapBrush(&bmp.bmp, None, None) else { return };
            let t = Matrix3x2 {
                M11: (r.right - r.left) / bmp.w as f32,
                M12: 0.0,
                M21: 0.0,
                M22: (r.bottom - r.top) / bmp.h as f32,
                M31: r.left,
                M32: r.top,
            };
            brush.SetTransform(&t);
            self.r.rt.FillRoundedRectangle(&rounded(r, radius), &brush);
        }
    }

    fn push_layer(&mut self, mask: Option<ID2D1Geometry>, opacity: f32) {
        let mut params = D2D1_LAYER_PARAMETERS {
            contentBounds: INFINITE,
            geometricMask: ManuallyDrop::new(mask),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: IDENTITY,
            opacity: opacity.clamp(0.0, 1.0),
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe {
            self.r.rt.PushLayer(&params, None::<&ID2D1Layer>);
            ManuallyDrop::drop(&mut params.geometricMask);
        }
        self.r.layers += 1;
    }

    /// Everything until the matching `pop` is composited at `opacity`.
    pub fn push_opacity(&mut self, opacity: f32) {
        self.push_layer(None, opacity);
    }

    /// Draw everything from here on `dy` DIPs lower (the floating capsule).
    pub fn set_offset_y(&mut self, dy: f32) {
        self.r.offset_y = dy;
        self.pop_translate();
    }

    /// Shift everything drawn until `pop_translate` by `dx` DIPs.
    pub fn push_translate(&mut self, dx: f32) {
        self.r.dx = dx;
        let t = Matrix3x2 { M31: dx, M32: self.r.offset_y, ..IDENTITY };
        unsafe { self.r.rt.SetTransform(&t) };
    }

    pub fn pop_translate(&mut self) {
        self.r.dx = 0.0;
        let t = Matrix3x2 { M32: self.r.offset_y, ..IDENTITY };
        unsafe { self.r.rt.SetTransform(&t) };
    }

    /// Where the mouse button is down this frame and how far in (the App).
    pub fn set_press(&mut self, at: Option<(f32, f32)>, k: f32) {
        self.r.press = at;
        self.r.press_k = k;
    }

    /// Draw a button whose hit area is `r` with `f`: shrunk a little about
    /// its centre while it is pressed, springing back on release.
    pub fn pressable(&mut self, r: Rect, f: impl FnOnce(&mut Self)) {
        self.pressable_in(r, r, f);
    }

    /// `pressable` for a control (`shape`) inside a bigger hit area (`hit`,
    /// e.g. a settings row): it shrinks about its own centre.
    pub fn pressable_in(&mut self, hit: Rect, shape: Rect, f: impl FnOnce(&mut Self)) {
        let s = press_scale_for(self.r.press, self.r.press_k, hit);
        if s == 1.0 {
            f(self);
            return;
        }
        let (cx, cy) = ((shape.left + shape.right) / 2.0, (shape.top + shape.bottom) / 2.0);
        let m = scale_about(cx, cy, s, self.r.dx, self.r.offset_y);
        unsafe { self.r.rt.SetTransform(&m) };
        f(self);
        let t = Matrix3x2 { M31: self.r.dx, M32: self.r.offset_y, ..IDENTITY };
        unsafe { self.r.rt.SetTransform(&t) };
    }

    pub fn pop(&mut self) {
        if self.r.layers > 0 {
            unsafe { self.r.rt.PopLayer() };
            self.r.layers -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cjk(c: char) -> bool {
        CJK_RANGES.iter().any(|&(a, b)| (a..=b).contains(&(c as u32)))
    }

    #[test]
    fn a_press_shrinks_only_what_it_is_on() {
        let b = rect(10.0, 10.0, 20.0, 20.0);
        assert_eq!(press_scale_for(None, 1.0, b), 1.0);
        assert_eq!(press_scale_for(Some((50.0, 50.0)), 1.0, b), 1.0, "pressed elsewhere");
        assert_eq!(press_scale_for(Some((20.0, 20.0)), 0.0, b), 1.0, "not yet");
        assert_eq!(press_scale_for(Some((20.0, 20.0)), 1.0, b), PRESS_SCALE);
        let half = press_scale_for(Some((20.0, 20.0)), 0.5, b);
        assert!(half < 1.0 && half > PRESS_SCALE);
        // The release springs back past 1 a little (k below 0): a bounce.
        assert!(press_scale_for(Some((20.0, 20.0)), -0.2, b) > 1.0);
    }

    #[test]
    fn scaling_keeps_the_centre_in_place() {
        let m = scale_about(30.0, 40.0, 0.5, 5.0, 7.0);
        let at = |x: f32, y: f32| (m.M11 * x + m.M31, m.M22 * y + m.M32);
        assert_eq!(at(30.0, 40.0), (35.0, 47.0), "centre, plus the translate");
        assert_eq!(at(40.0, 40.0), (40.0, 47.0), "half as far from it");
        assert_eq!(scale_about(0.0, 0.0, 1.0, 5.0, 7.0).M31, 5.0);
    }

    #[test]
    fn cjk_ranges_cover_chinese_and_japanese_but_not_latin() {
        for c in ['\u{8a5e}', '\u{6b4c}', '\u{3042}', '\u{30ab}', '\u{3001}', '\u{ff01}', '\u{20bb7}'] {
            assert!(cjk(c), "{c} should use the CJK font");
        }
        for c in ['A', 'z', '0', ':', '\u{e9}', '\u{266a}'] {
            assert!(!cjk(c), "{c} should keep the Latin font");
        }
        assert!(CJK_RANGES.iter().all(|&(a, b)| a <= b));
    }
}

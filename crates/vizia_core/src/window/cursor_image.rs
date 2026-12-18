use std::sync::Arc;

/// The largest width or height a [`CursorImage`] may have (the platforms' common limit).
pub const MAX_CURSOR_IMAGE_SIZE: u16 = 2048;

/// A cursor drawn by the app: RGBA pixels (8 bits each, not premultiplied, rows top to
/// bottom) and the hotspot, the pixel that points.
///
/// Set it with [`WindowEvent::SetCursorImage`](crate::window::WindowEvent::SetCursorImage).
/// The pixels are shared, so a clone is cheap; the window backend builds the platform
/// cursor once per distinct image and reuses it.
///
/// The image is in physical pixels: an app that wants the same size at every scale
/// factor makes one image per scale.
#[derive(Clone)]
pub struct CursorImage {
    rgba: Arc<[u8]>,
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
}

/// Why [`CursorImage::from_rgba`] refused an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorImageError {
    /// Width or height is 0 or larger than [`MAX_CURSOR_IMAGE_SIZE`].
    BadSize { width: u16, height: u16 },
    /// The byte count isn't `width * height * 4`.
    BadByteCount { expected: usize, actual: usize },
    /// The hotspot lies outside the image.
    HotspotOutside { hotspot_x: u16, hotspot_y: u16 },
}

impl std::fmt::Display for CursorImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSize { width, height } => write!(
                f,
                "cursor image is {width}x{height}; each side must be 1..={MAX_CURSOR_IMAGE_SIZE}"
            ),
            Self::BadByteCount { expected, actual } => {
                write!(f, "cursor image has {actual} bytes, not {expected} (width * height * 4)")
            }
            Self::HotspotOutside { hotspot_x, hotspot_y } => {
                write!(f, "cursor hotspot ({hotspot_x}, {hotspot_y}) lies outside the image")
            }
        }
    }
}

impl std::error::Error for CursorImageError {}

impl CursorImage {
    /// A cursor from `width * height` RGBA pixels and its hotspot.
    pub fn from_rgba(
        rgba: impl Into<Arc<[u8]>>,
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
    ) -> Result<Self, CursorImageError> {
        let rgba = rgba.into();
        if width == 0
            || height == 0
            || width > MAX_CURSOR_IMAGE_SIZE
            || height > MAX_CURSOR_IMAGE_SIZE
        {
            return Err(CursorImageError::BadSize { width, height });
        }
        let expected = width as usize * height as usize * 4;
        if rgba.len() != expected {
            return Err(CursorImageError::BadByteCount { expected, actual: rgba.len() });
        }
        if hotspot_x >= width || hotspot_y >= height {
            return Err(CursorImageError::HotspotOutside { hotspot_x, hotspot_y });
        }
        Ok(Self { rgba, width, height, hotspot_x, hotspot_y })
    }

    /// The pixels: RGBA, rows top to bottom.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Width in pixels.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u16 {
        self.height
    }

    /// The pixel that points, as (x, y) from the top-left corner.
    pub fn hotspot(&self) -> (u16, u16) {
        (self.hotspot_x, self.hotspot_y)
    }
}

/// Two images are equal when they draw the same cursor: same size, hotspot and pixels
/// (clones of one image compare without reading the pixels).
impl PartialEq for CursorImage {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.hotspot_x == other.hotspot_x
            && self.hotspot_y == other.hotspot_y
            && (Arc::ptr_eq(&self.rgba, &other.rgba) || self.rgba == other.rgba)
    }
}

impl Eq for CursorImage {}

impl std::fmt::Debug for CursorImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CursorImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("hotspot", &(self.hotspot_x, self.hotspot_y))
            .finish_non_exhaustive()
    }
}

/// The platform cursors a window backend has built from [`CursorImage`]s, so each
/// distinct image is built once. `C` is the backend's cursor type.
#[derive(Debug)]
pub struct CursorImageCache<C> {
    entries: Vec<(CursorImage, C)>,
}

impl<C> Default for CursorImageCache<C> {
    fn default() -> Self {
        Self { entries: Vec::new() }
    }
}

impl<C> CursorImageCache<C> {
    /// The cursor built from `image`, if one was.
    pub fn get(&self, image: &CursorImage) -> Option<&C> {
        self.entries.iter().find(|(i, _)| i == image).map(|(_, c)| c)
    }

    /// The cursor built from `image`; `build` makes it the first time.
    pub fn get_or_build(
        &mut self,
        image: &CursorImage,
        build: impl FnOnce(&CursorImage) -> C,
    ) -> &C {
        let at = match self.entries.iter().position(|(i, _)| i == image) {
            Some(at) => at,
            None => {
                let cursor = build(image);
                self.entries.push((image.clone(), cursor));
                self.entries.len() - 1
            }
        };
        &self.entries[at].1
    }

    /// How many cursors were built.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no cursor was built yet.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

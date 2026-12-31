//! A fresh, import-free WebAssembly instance per diagram.
#![cfg(target_arch = "wasm32")]
use resvg::{tiny_skia, usvg};
use std::cell::RefCell;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IMAGE: RefCell<Option<tiny_skia::Pixmap>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
pub extern "C" fn input(size: usize) -> *mut u8 {
    if size > 32 * 1024 {
        return std::ptr::null_mut();
    }
    INPUT.with_borrow_mut(|bytes| {
        bytes.resize(size, 0);
        bytes.as_mut_ptr()
    })
}

fn draw(bytes: &[u8]) -> Option<tiny_skia::Pixmap> {
    let source = std::str::from_utf8(bytes).ok()?;
    let diagram = tikra::convert(source).ok()?;
    if diagram.svg.len() > 4 * 1024 * 1024 {
        return None;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&diagram.svg, &options).ok()?;
    if tree.root().children().is_empty() {
        return None;
    }
    let size = tree.size();
    let ratio = size.width() / size.height();
    if !(0.1..=16.).contains(&ratio) {
        return None;
    }
    // Render at twice the intended display size. Small figures should keep
    // normal-sized labels instead of stretching across the entire chat.
    let scale = 3.2_f32
        .max(320. / size.width())
        .min(1728. / size.width())
        .min(1088. / size.height());
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut image = tiny_skia::Pixmap::new(width, height)?;
    image.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    // GPUI accepts BGRA. Only the opaque pixel buffer leaves this worker.
    for pixel in image.data_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(image)
}

#[unsafe(no_mangle)]
pub extern "C" fn render() -> *const u8 {
    IMAGE.with_borrow_mut(|image| {
        *image = INPUT.with_borrow(|bytes| draw(bytes));
        image
            .as_ref()
            .map_or(std::ptr::null(), |image| image.data().as_ptr())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn width() -> u32 {
    IMAGE.with_borrow(|image| image.as_ref().map_or(0, tiny_skia::Pixmap::width))
}

#[unsafe(no_mangle)]
pub extern "C" fn height() -> u32 {
    IMAGE.with_borrow(|image| image.as_ref().map_or(0, tiny_skia::Pixmap::height))
}

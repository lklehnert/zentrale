//! A fresh, import-free WebAssembly instance per diagram or formula.
#![cfg(target_arch = "wasm32")]
use resvg::{tiny_skia, usvg};
use std::cell::{Cell, RefCell};

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static IMAGE: RefCell<Option<tiny_skia::Pixmap>> = const { RefCell::new(None) };
    static BASELINE: Cell<f32> = const { Cell::new(0.) };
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

fn draw(bytes: &[u8], mode: u32) -> Option<tiny_skia::Pixmap> {
    let source = std::str::from_utf8(bytes).ok()?;
    let formula = mode != 0;
    let display = mode == 2;
    let svg = if formula {
        if bytes.len() > 4096 {
            return None;
        }
        let options = mathra::Options {
            display,
            strict: true,
            max_width: display.then_some(40.),
            ..Default::default()
        };
        mathra::convert(source, &options).ok()?.svg
    } else {
        tikra::convert(source).ok()?.svg
    };
    if svg.len() > 4 * 1024 * 1024 {
        return None;
    }
    let options = usvg::Options {
        font_size: if display { 20. } else { 18. },
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    if tree.root().children().is_empty() {
        return None;
    }
    let size = tree.size();
    let scale = if formula {
        // Mathra expresses the descent in em on the root SVG. Keep it
        // relative to the image, so subscripts sit below the text baseline.
        let offset: f32 = svg
            .split_once("vertical-align: ")?
            .1
            .split_once("em")?
            .0
            .parse()
            .ok()?;
        BASELINE.set(1. + offset * options.font_size / size.height());
        2.
    } else {
        if !(0.1..=16.).contains(&(size.width() / size.height())) {
            return None;
        }
        3.2_f32.max(320. / size.width())
    };
    let scale = scale.min(1728. / size.width()).min(1088. / size.height());
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut image = tiny_skia::Pixmap::new(width, height)?;
    if !formula {
        image.fill(tiny_skia::Color::WHITE);
    }
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    // GPUI accepts BGRA. Only bounded pixels and geometry leave this worker.
    for pixel in image.data_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(image)
}

#[unsafe(no_mangle)]
pub extern "C" fn render(mode: u32) -> *const u8 {
    IMAGE.with_borrow_mut(|image| {
        *image = INPUT.with_borrow(|bytes| draw(bytes, mode));
        image
            .as_ref()
            .map_or(std::ptr::null(), |image| image.data().as_ptr())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn baseline() -> f32 {
    BASELINE.get()
}

#[unsafe(no_mangle)]
pub extern "C" fn width() -> u32 {
    IMAGE.with_borrow(|image| image.as_ref().map_or(0, tiny_skia::Pixmap::width))
}

#[unsafe(no_mangle)]
pub extern "C" fn height() -> u32 {
    IMAGE.with_borrow(|image| image.as_ref().map_or(0, tiny_skia::Pixmap::height))
}

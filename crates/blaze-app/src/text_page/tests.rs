use super::*;
use blaze_app_core::text_file::paint::Span;

fn span(from: u32, to: u32, bold: bool, italic: bool) -> Span {
    Span {
        from,
        to,
        colour: 0xFF0000FF,
        bold,
        italic,
        underlined: false,
    }
}

#[test]
fn colours_are_mixed_with_the_page() {
    assert_eq!(over(0x000000FF, 0xFFFFFFFF), Color32::WHITE);
    assert_eq!(over(0x102030FF, 0xFFFFFF00), Color32::from_rgb(16, 32, 48));
    assert_eq!(over(0x000000FF, 0xFF800080), Color32::from_rgb(128, 64, 0));
}

#[test]
fn a_piece_of_a_line_has_its_own_styles() {
    let line = Drawn {
        spans: vec![
            span(0, 4, false, false),
            span(4, 10, true, false),
            span(12, 20, false, true),
        ],
        ..Drawn::default()
    };
    let style = |from, to, bold, italic| Styled {
        from,
        to,
        bold,
        italic,
    };
    assert_eq!(
        styles(&line, 0, 20),
        [style(4, 10, true, false), style(12, 20, false, true)]
    );
    assert_eq!(
        styles(&line, 8, 16),
        [style(0, 2, true, false), style(4, 8, false, true)]
    );
    assert!(styles(&line, 0, 4).is_empty());
}

const SIZE: (u32, u32) = (1000, 400);

/// The page's pixels, drawn without a window. `None` on a PC without a graphics card that can.
fn drawn(frame: &Frame, set: Set, dark: bool) -> Option<Vec<[u8; 4]>> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: blaze_render::gpu::backends(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).ok()?;
    let mut page = TextPage::new(&device, std::sync::Arc::new(|| ()));
    page.fonts.now = TextFont::open("");
    let px = 26.0;
    let cell = Cell::new(px, page.fonts.now.as_mut()?.sizes(px));
    let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(1000.0, 400.0));
    let place = Place::new(area, 2.0, cell, set, frame.off, 0.0);
    page.draw(&device, &queue, SIZE, dark, false, frame, &place);
    let row = SIZE.0 * 4;
    let row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * SIZE.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        page.target().as_image_copy(),
        wgpu::ImageCopyBuffer {
            buffer: &buffer,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        page.target().size(),
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::Maintain::Wait);
    let bytes = buffer.slice(..).get_mapped_range();
    let lines = bytes.chunks(row as usize);
    let pixels = lines.flat_map(|l| l[..SIZE.0 as usize * 4].chunks(4));
    Some(pixels.map(|p| p.try_into().unwrap()).collect())
}

fn at(pixels: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
    pixels[(y * SIZE.0 + x) as usize]
}

/// As on the first try: a page without a scroll bar stopped the program.
#[test]
fn an_empty_file_is_an_empty_page() {
    let frame = Frame {
        thumb: (0.0, 1.0),
        ..Frame::default()
    };
    for dark in [true, false] {
        let Some(pixels) = drawn(&frame, Set::default(), dark) else {
            return eprintln!("no graphics here: skipped");
        };
        let paper = over(theme::page(dark).background, theme::page(dark).background);
        assert_eq!(at(&pixels, 500, 200), paper.to_array());
        assert_eq!(at(&pixels, 50, 200), [0; 4], "Browse is there");
        assert_eq!(at(&pixels, 500, 25), [0; 4], "and the toolbar");
    }
}

#[test]
fn letters_selections_and_the_bar_are_where_they_belong() {
    let line = |text: &str, number| Drawn {
        text: text.into(),
        number: Some(number),
        ..Drawn::default()
    };
    let block = "\u{2588}".repeat(4);
    let frame = Frame {
        lines: vec![
            line(&format!("{block}    "), 1),
            Drawn {
                selected: Some((1, 3)),
                selected_past: true,
                ..line("    ", 2)
            },
            line(&"x".repeat(9000), 3),
        ],
        thumb: (0.0, 0.25),
        widest: 9000,
        ..Frame::default()
    };
    let set = Set {
        margin: 5,
        measure: 0,
        widest: 9000,
    };
    let Some(pixels) = drawn(&frame, set, true) else {
        return eprintln!("no graphics here: skipped");
    };
    let page = theme::page(true);
    let colour = |c| over(page.background, c).to_array();
    let cell = Cell::new(26.0, TextFont::open("").unwrap().sizes(26.0));
    let left = (100.0 + 16.0 + 5.0 * cell.width).round();
    let x = |column: f32| (left + column * cell.width) as u32;
    let y = |line: f32| (50.0 + 36.0 + line * cell.height) as u32;
    assert_eq!(at(&pixels, x(1.5), y(0.5)), colour(page.foreground));
    assert_eq!(at(&pixels, x(5.0), y(0.5)), colour(page.background));
    // From the second letter to the third, and the line break.
    for (column, selected) in [
        (0.5, false),
        (1.5, true),
        (2.5, true),
        (3.5, false),
        (4.5, true),
    ] {
        let want = if selected {
            page.selection
        } else {
            page.background
        };
        assert_eq!(at(&pixels, x(column), y(1.5)), colour(want), "{column}");
    }
    // The long line goes on to the right edge.
    let ink = |from: u32, to: u32| {
        (from..to).any(|x| (y(2.0)..y(3.0)).any(|y| at(&pixels, x, y) != colour(page.background)))
    };
    assert!(ink(900, 940));
    assert!(ink(x(-4.0), x(-1.9)), "its number");
    assert!(!ink(x(-1.9), x(-0.1)));
    let bar = (50..400).filter(|y| at(&pixels, 988, *y) != colour(page.background));
    assert!((80..100).contains(&bar.count()));
}

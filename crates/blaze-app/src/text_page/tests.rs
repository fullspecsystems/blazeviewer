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
        styles(&line, 0, 20, false),
        [style(4, 10, true, false), style(12, 20, false, true)]
    );
    assert_eq!(
        styles(&line, 8, 16, false),
        [style(0, 2, true, false), style(4, 8, false, true)]
    );
    assert!(styles(&line, 0, 4, false).is_empty());
    assert!(styles(&line, 0, 20, true).is_empty());
}

pub(super) const SIZE: (u32, u32) = (1000, 400);

/// A page without a window.
pub(super) struct Screen {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub page: TextPage,
}

/// `None` on a PC without a graphics card that can, or without a font.
pub(super) fn screen(font: &str) -> Option<Screen> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: blaze_render::gpu::backends(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).ok()?;
    let mut page = TextPage::new(&device, std::sync::Arc::new(|| ()));
    page.fonts.put(TextFont::open(font)?);
    Some(Screen {
        device,
        queue,
        page,
    })
}

const PX: f32 = 26.0;

/// The page's pixels in the system's font.
fn drawn(frame: &Frame, set: Set, dark: bool) -> Option<Vec<[u8; 4]>> {
    let mut screen = screen("")?;
    let cell = Cell::new(PX, screen.page.fonts.now()?.font.sizes(PX));
    Some(pixels(&mut screen, cell, frame, set, dark))
}

fn pixels(screen: &mut Screen, cell: Cell, frame: &Frame, set: Set, dark: bool) -> Vec<[u8; 4]> {
    let Screen {
        device,
        queue,
        page,
    } = screen;
    let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(1000.0, 400.0));
    let place = Place::new(area, 2.0, cell, set, frame.off, 0.0);
    page.draw(device, queue, SIZE, dark, false, frame, &place);
    read(screen)
}

/// What's on the page.
pub(super) fn read(screen: &Screen) -> Vec<[u8; 4]> {
    let Screen {
        device,
        queue,
        page,
    } = screen;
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
    pixels.map(|p| p.try_into().unwrap()).collect()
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
        wraps: false,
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

/// Letters are numbers in a font, and another font has others for the same ones. So pictures of the font before came up on the page.
#[test]
fn another_font_has_letters_of_its_own() {
    let (Some(mut screen), Some(other)) = (screen(""), TextFont::open("Consolas")) else {
        return eprintln!("no graphics or no font here: skipped");
    };
    if other.family() != "Consolas" {
        return eprintln!("no Consolas here: skipped");
    }
    let line = Drawn {
        text: (' '..='}').collect(),
        ..Drawn::default()
    };
    let frame = Frame {
        lines: vec![line],
        thumb: (0.0, 1.0),
        ..Frame::default()
    };
    // All signs, as some letter of the one has to have the number of another one in the other.
    // The same cell for both, so that only the letters can differ.
    let cell = Cell::new(PX, screen.page.fonts.now().unwrap().font.sizes(PX));
    let draw = |screen: &mut Screen| pixels(screen, cell, &frame, Set::default(), true);
    let before = draw(&mut screen);
    screen.page.fonts.put(other);
    screen.page.lines = Lines::default();
    let after = draw(&mut screen);
    screen.page.atlas = Atlas::new(true);
    let fresh = draw(&mut screen);
    assert!(before != fresh, "the fonts look different");
    assert!(after == fresh, "nothing is left of the first one");
}

/// A long line of other letters than ours takes as much as a thousand short ones. What the page shows now stays in any case.
#[test]
fn laid_out_lines_take_only_so_much_memory() {
    let Some(mut screen) = screen("") else {
        return eprintln!("no graphics or no font here: skipped");
    };
    let font = &mut screen.page.fonts.now().unwrap().font;
    let mut lines = Lines::default();
    let long = |n: usize| format!("{n} {}", "\u{E9}".repeat(2000));
    for n in 0..20 {
        lines.get(font, &long(n), Vec::new(), PX);
    }
    let (count, bytes) = (lines.all.len(), lines.bytes());
    assert!(bytes > 20 * 2000 * 30, "{bytes}");
    lines.tidy(bytes);
    assert_eq!(lines.all.len(), count);
    for n in 3..5 {
        lines.get(font, &long(n), Vec::new(), PX);
    }
    lines.tidy(bytes - 1);
    assert_eq!(lines.all.len(), 2, "what was needed last");
    assert!(lines.bytes() < bytes / 9);
}

/// The pictures in old texts are made of blocks that touch. Nothing is between them, and no edge is soft.
#[test]
fn a_dos_screens_blocks_join() {
    let Some(mut screen) = screen("") else {
        return eprintln!("no graphics here: skipped");
    };
    let font = TextFont::from_bytes(blaze_app_core::text_file::dos_font()).unwrap();
    screen.page.fonts.put(font);
    let line = |text: &str| Drawn {
        text: text.into(),
        ..Drawn::default()
    };
    let frame = Frame {
        lines: vec![
            line("\u{2588}\u{2588} A\u{DF}"),
            line("\u{2588}\u{2580}\u{2584}g"),
        ],
        thumb: (0.0, 1.0),
        ..Frame::default()
    };
    // 13 points at twice the size: each of the font's pixels is two of these.
    let cell = Cell::dos(PX);
    assert_eq!((cell.width, cell.height, cell.underline), (16.0, 32.0, 2.0));
    let pixels = pixels(&mut screen, cell, &frame, Set::default(), true);
    let page = theme::page(true);
    let (paper, ink) = [page.background, page.foreground]
        .map(|c| over(page.background, c).to_array())
        .into();
    let is = |p: [u8; 4]| match p {
        p if p == ink => true,
        p if p == paper => false,
        p => panic!("a soft edge: {p:?}"),
    };
    let (left, top) = (100 + 56, 50 + 36);
    let mut all = Vec::new();
    for y in 0..64 {
        let row = (0..16 * 5).map(|x| is(at(&pixels, left + x, top + y)));
        all.push(row.collect::<Vec<_>>());
    }
    assert!(all[..32].iter().all(|r| r[..32].iter().all(|p| *p)));
    for (y, row) in all[32..].iter().enumerate() {
        assert!(row[..16].iter().all(|p| *p), "under the first block: {y}");
        // Where the upper half ends, the lower one begins.
        let upper = row[16];
        assert!(row[16..32].iter().all(|p| *p == upper), "{y}");
        assert!(row[32..48].iter().all(|p| *p != upper), "{y}");
        assert!(upper == (y < 14), "{y}");
    }
    // Two of these pixels are one of that screen's.
    for pair in all.chunks(2) {
        assert_eq!(pair[0], pair[1]);
        assert!(pair[0].chunks(2).all(|p| p[0] == p[1]));
    }
    assert!(all[..32].iter().any(|r| r[48..64].contains(&true)), "an A");
}

#[test]
fn shift_turns_the_wheel_sideways() {
    assert_eq!(turned(0.0, -2.0, false), (0.0, -2.0));
    assert_eq!(turned(0.0, -2.0, true), (-2.0, 0.0), "down is to the right");
    // A wheel that tilts is sideways already.
    assert_eq!(turned(1.0, 0.0, false), (1.0, 0.0));
    assert_eq!(turned(1.0, 0.0, true), (1.0, 0.0));
}

/// Long numbers begin far to the left of where the scrolled text goes out of sight. Their first digits went with it (Codex, 2027-01-01).
#[test]
fn line_numbers_are_whole_while_the_text_is_scrolled_sideways() {
    let Some(mut screen) = screen("") else {
        return eprintln!("no graphics here: skipped");
    };
    let cell = Cell::new(PX, screen.page.fonts.now().unwrap().font.sizes(PX));
    let frame = Frame {
        lines: vec![Drawn {
            text: "x".repeat(300),
            number: Some(12_345_678),
            ..Drawn::default()
        }],
        widest: 300,
        ..Frame::default()
    };
    let set = Set {
        margin: 12,
        measure: 0,
        widest: 300,
        wraps: false,
    };
    let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(1000.0, 400.0));
    let mut numbers = [0.0, 300.0].map(|sideways| {
        let place = Place::new(area, 2.0, cell, set, 0.0, sideways);
        let (device, queue) = (&screen.device, &screen.queue);
        (screen.page).draw(device, queue, SIZE, true, false, &frame, &place);
        let pixels = read(&screen);
        let all = (50..400).flat_map(|y| (100..place.edge as u32).map(move |x| (x, y)));
        all.map(|(x, y)| at(&pixels, x, y)).collect::<Vec<_>>()
    });
    let paper = theme::page(true).background.to_be_bytes();
    assert!(numbers[0].iter().any(|p| *p != paper), "there's a number");
    let [still, scrolled] = &mut numbers;
    assert!(still == scrolled, "it lost some of its digits");
}

/// What was found in a long line that isn't wrapped could be far to the right of the window, and nobody saw it (Codex, 2027-01-01).
#[test]
fn the_page_goes_sideways_to_what_was_found() {
    let Some(mut screen) = screen("") else {
        return eprintln!("no graphics here: skipped");
    };
    let page = &mut screen.page;
    let cell = Cell::new(PX, page.fonts.now().unwrap().font.sizes(PX));
    let set = Set {
        margin: 5,
        widest: 9000,
        ..Set::default()
    };
    let area = Rect::from_min_max(pos2(100.0, 50.0), pos2(1000.0, 400.0));
    let place = |sideways| Place::new(area, 2.0, cell, set, 0.0, sideways);
    let frame = |bytes: usize, selected| Frame {
        lines: vec![Drawn {
            text: "x".repeat(bytes),
            found: vec![(2, 5), (150, 153)],
            selected: Some(selected),
            ..Drawn::default()
        }],
        ..Frame::default()
    };
    // A line with its letters placed, and one that's only counted.
    for bytes in [200, 9000] {
        page.finds_again();
        let far = frame(bytes, (150, 153));
        let to = page.goes_to_found(&far, &place(0.0)).unwrap();
        let seen = place(to);
        let (from, end) = (150.0 * cell.width, 153.0 * cell.width);
        assert!(seen.begin() + from >= seen.left, "{bytes}: {to}");
        assert!(seen.begin() + end <= area.right(), "{bytes}: {to}");
        // Then it's somebody's own to scroll, until they want the next one, or this one again.
        assert_eq!(page.goes_to_found(&far, &place(0.0)), None);
        let first = frame(bytes, (2, 5));
        assert_eq!(page.goes_to_found(&first, &seen), Some(0.0));
        page.finds_again();
        assert_eq!(page.goes_to_found(&first, &place(0.0)), Some(0.0));
    }
    // What somebody has selected themselves isn't looked for.
    assert_eq!(
        page.goes_to_found(&frame(200, (100, 120)), &place(0.0)),
        None
    );
}

/// A finger stays down while another file comes, as with the arrow keys. It went on scrolling in that one, and threw it when it was lifted
/// (Codex, 2027-01-01).
#[test]
fn a_finger_is_for_the_text_that_it_went_down_on() {
    let Some(Screen { mut page, .. }) = screen("") else {
        return eprintln!("no graphics here: skipped");
    };
    let now = Instant::now();
    page.finger_down();
    page.throw(0.0, 900.0, now);
    assert!(page.glides.is_none(), "there's no text");
    page.fingers = true;
    page.throw(0.0, 900.0, now);
    assert!(page.glides.is_some());
    page.fingers = true;
    page.let_go();
    page.throw(0.0, 900.0, now);
    assert!(page.glides.is_none(), "another one is there");
}

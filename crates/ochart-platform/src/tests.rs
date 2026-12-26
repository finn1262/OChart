use crate::{
    Cursor, FileDialogOptions, ImageData, InputEvent, Key, Modifiers, MouseButton, PlatformError,
    PlatformErrorKind, PlatformWindow, WHEEL_PIXELS_PER_NOTCH, WindowOptions,
};

struct DummyWindow {
    cursor: Cursor,
}

impl PlatformWindow for DummyWindow {
    fn client_size(&self) -> (u32, u32) {
        (640, 480)
    }

    fn dpi_scale(&self) -> f32 {
        1.5
    }

    fn raw_handle(&self) -> isize {
        0x1234
    }

    fn set_title(&self, _title: &str) {}

    fn request_redraw(&self) {}

    fn pump_events(&mut self) -> Vec<InputEvent> {
        vec![InputEvent::CloseRequested]
    }

    fn set_cursor(&mut self, cursor: Cursor) {
        self.cursor = cursor;
    }
}

#[test]
fn key_vocabulary_normalises_printable_characters() {
    assert_eq!(Key::from_char('A'), Key::Char('a'));
    assert_eq!(Key::from_char('a'), Key::Char('a'));
    assert_eq!(Key::from_char('Z'), Key::Char('z'));
    assert_eq!(Key::from_char('1'), Key::Char('1'));
    assert_eq!(Key::from_char('!'), Key::Char('!'));
    assert_eq!(Key::from_char(' '), Key::Space);
    assert_eq!(Key::from_char('\u{00c4}'), Key::Char('\u{00e4}'));
    // U+0130 lowercases to two code points ("i" + combining dot), so it is left unchanged.
    assert_eq!(Key::from_char('\u{0130}'), Key::Char('\u{0130}'));
    assert_eq!(Key::from_char('\n'), Key::Char('\n'));

    assert_eq!(Key::Char('a').char(), Some('a'));
    assert_eq!(Key::Space.char(), Some(' '));
    assert_eq!(Key::Escape.char(), None);
    assert_eq!(Key::F12.char(), None);

    // Exhaustive sanity for the named function keys.
    let function_keys = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    assert_eq!(function_keys.len(), 12);
    assert!(function_keys.windows(2).all(|pair| pair[0] != pair[1]));
}

#[test]
fn modifiers_and_events_are_plain_values() {
    let none = Modifiers::NONE;
    assert!(none.is_empty());
    assert_eq!(none, Modifiers::default());
    let combo = none.with_shift().with_ctrl();
    assert_eq!(combo, Modifiers::new(true, true, false));
    assert!(!combo.is_empty());

    let event = InputEvent::KeyDown {
        key: Key::Char('c'),
        modifiers: Modifiers::NONE.with_ctrl(),
        repeat: false,
    };
    assert_eq!(event.clone(), event);
    let changed = InputEvent::ModifiersChanged(combo);
    assert_eq!(changed.clone(), changed);
    assert_ne!(changed, InputEvent::ModifiersChanged(Modifiers::NONE));
    let leave = InputEvent::MouseLeave;
    assert_eq!(leave.clone(), leave);
    assert_ne!(leave, InputEvent::Focused(false));
    assert_ne!(
        event,
        InputEvent::TextInput("c".to_owned()),
        "key events and text input are distinct"
    );
    let wheel = InputEvent::Wheel {
        x: 10.0,
        y: 20.0,
        delta_x: 0.0,
        delta_y: WHEEL_PIXELS_PER_NOTCH,
        modifiers: Modifiers::NONE,
    };
    assert!(matches!(wheel, InputEvent::Wheel { delta_y, .. } if delta_y > 0.0));
    let _ = MouseButton::Middle;
    let _ = MouseButton::Right;
}

#[test]
fn window_options_and_trait_object_work() {
    let overlapped = WindowOptions::overlapped("OChart", 800, 600);
    assert_eq!(overlapped.title, "OChart");
    assert_eq!((overlapped.width, overlapped.height), (800, 600));
    assert!(!overlapped.borderless);
    assert_eq!(overlapped.min_size, None);

    let popup = WindowOptions::popup("Popup", 320, 240).with_min_size(200, 120);
    assert!(popup.borderless);
    assert_eq!(popup.min_size, Some((200, 120)));

    let mut window = DummyWindow {
        cursor: Cursor::Arrow,
    };
    assert_eq!(window.client_size(), (640, 480));
    assert_eq!(window.dpi_scale(), 1.5);
    assert_eq!(window.raw_handle(), 0x1234);
    window.set_cursor(Cursor::IBeam);
    assert_eq!(window.cursor, Cursor::IBeam);
    assert_eq!(window.pump_events(), vec![InputEvent::CloseRequested]);

    let mut boxed: Box<dyn PlatformWindow> = Box::new(window);
    boxed.set_cursor(Cursor::Hand);
    boxed.set_title("ignored");
    boxed.request_redraw();
    assert_eq!(boxed.pump_events().len(), 1);
    assert_eq!(Cursor::default(), Cursor::Arrow);
}

#[test]
fn image_data_validates_shape() {
    let image = ImageData::new(2, 2, vec![255; 16]).expect("2x2 RGBA is valid");
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(image.rgba.len(), 16);

    assert!(matches!(
        ImageData::new(2, 2, vec![0; 15]),
        Err(error) if error.kind() == PlatformErrorKind::InvalidArgument
    ));
    assert!(ImageData::new(0, 2, Vec::new()).is_err());
    assert!(ImageData::new(2, 0, Vec::new()).is_err());
    assert!(ImageData::new(u32::MAX, u32::MAX, vec![0; 4]).is_err());
}

#[test]
fn platform_errors_and_dialog_options() {
    let error = PlatformError::invalid_argument("bad size");
    assert_eq!(error.kind(), PlatformErrorKind::InvalidArgument);
    assert_eq!(error.message(), "bad size");
    assert_eq!(error.to_string(), "invalid argument: bad size");

    let unsupported = PlatformError::unsupported("no tray");
    assert_eq!(unsupported.kind(), PlatformErrorKind::Unsupported);

    let io_error = PlatformError::from(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"));
    assert_eq!(io_error.kind(), PlatformErrorKind::Io);
    assert!(io_error.to_string().contains("gone"));

    let options = FileDialogOptions::new("Open data")
        .with_filter("CSV files", &["*.csv"])
        .with_filter("All files", &["*.*"]);
    assert_eq!(options.title, "Open data");
    assert_eq!(options.filters.len(), 2);
    assert_eq!(options.filters[0].patterns, vec!["*.csv".to_owned()]);
    assert_eq!(FileDialogOptions::default().filters.len(), 0);
}

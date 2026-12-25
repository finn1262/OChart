//! Headless Spike B proof: own text layout, caret/selection geometry, DirectWrite rasterization,
//! focus handling, hit-testing, a button, a splitter and clipboard commands rendered into a
//! software canvas at 100% and 150% DPI.
//!
//! The proof deliberately depends only on the text crates so it runs on every CI runner without a
//! window. The OS clipboard roundtrip lives in `ochart-platform-windows` tests.

use ochart_text::{TextLayout, TextStyle, layout_text, layout_text_ellipsized};
use ochart_text_directwrite::{DirectWriteRasterizer, TextAlign, TextRasterizer};

const LOGICAL_WIDTH: u32 = 900;
const LOGICAL_HEIGHT: u32 = 180;
const UI_FONT_PX: f32 = 13.0;

const BACKGROUND: [u8; 4] = [18, 22, 30, 255];
const FIELD_BG: [u8; 4] = [34, 40, 52, 255];
const FIELD_BORDER: [u8; 4] = [70, 82, 102, 255];
const PANE_LEFT: [u8; 4] = [28, 34, 44, 255];
const PANE_RIGHT: [u8; 4] = [32, 38, 50, 255];
const BUTTON_BG: [u8; 4] = [58, 66, 82, 255];
const BUTTON_ACTIVE: [u8; 4] = [46, 160, 87, 255];
const SELECTION: [u8; 4] = [38, 79, 120, 255];
const FOCUS_RING: [u8; 4] = [96, 165, 250, 255];
const CARET: [u8; 4] = [240, 244, 250, 255];
const TEXT_COLOR: [u8; 4] = [232, 238, 246, 255];
const DIVIDER: [u8; 4] = [130, 146, 172, 255];

/// Logical layout of the proof widgets (scaled by the DPI scale at render time).
struct Rects {
    input: (f32, f32, f32, f32),
    button: (f32, f32, f32, f32),
    splitter_track: (f32, f32, f32, f32),
    panes: (f32, f32, f32, f32),
}

const RECTS: Rects = Rects {
    input: (24.0, 28.0, 300.0, 38.0),
    button: (344.0, 28.0, 96.0, 38.0),
    splitter_track: (24.0, 96.0, 520.0, 14.0),
    panes: (24.0, 124.0, 520.0, 40.0),
};

const INPUT_PAD_X: f32 = 8.0;
const INPUT_PAD_Y: f32 = 8.0;

/// Minimal software RGBA canvas for the proof.
struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 4]>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![BACKGROUND; (width * height) as usize],
        }
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * self.width + x) as usize]
    }

    fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let x0 = x.floor().max(0.0).min(self.width as f32) as u32;
        let y0 = y.floor().max(0.0).min(self.height as f32) as u32;
        let x1 = (x + w).ceil().max(0.0).min(self.width as f32) as u32;
        let y1 = (y + h).ceil().max(0.0).min(self.height as f32) as u32;
        for py in y0..y1 {
            for px in x0..x1 {
                self.pixels[(py * self.width + px) as usize] = color;
            }
        }
    }

    fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, thickness: f32, color: [u8; 4]) {
        self.fill_rect(x, y, w, thickness, color);
        self.fill_rect(x, y + h - thickness, w, thickness, color);
        self.fill_rect(x, y, thickness, h, color);
        self.fill_rect(x + w - thickness, y, thickness, h, color);
    }

    fn blit_coverage(&mut self, left: i32, top: i32, w: u32, h: u32, alpha: &[u8], color: [u8; 4]) {
        for row in 0..h {
            let py = top + row as i32;
            if py < 0 || py >= self.height as i32 {
                continue;
            }
            for column in 0..w {
                let px = left + column as i32;
                if px < 0 || px >= self.width as i32 {
                    continue;
                }
                let coverage = f32::from(alpha[(row * w + column) as usize]) / 255.0;
                if coverage <= 0.0 {
                    continue;
                }
                let destination = &mut self.pixels[(py as u32 * self.width + px as u32) as usize];
                for channel in 0..3 {
                    let blended = f32::from(color[channel]) * coverage
                        + f32::from(destination[channel]) * (1.0 - coverage);
                    destination[channel] = blended.round().clamp(0.0, 255.0) as u8;
                }
                destination[3] = 255;
            }
        }
    }

    fn count_color(&self, area: (f32, f32, f32, f32), color: [u8; 4]) -> usize {
        let (x, y, w, h) = area;
        let x0 = x.floor().max(0.0) as u32;
        let y0 = y.floor().max(0.0) as u32;
        let x1 = (x + w).ceil().min(self.width as f32) as u32;
        let y1 = (y + h).ceil().min(self.height as f32) as u32;
        let mut count = 0;
        for py in y0..y1 {
            for px in x0..x1 {
                if self.pixel(px, py) == color {
                    count += 1;
                }
            }
        }
        count
    }

    fn count_bright(&self, area: (f32, f32, f32, f32)) -> usize {
        let (x, y, w, h) = area;
        let x0 = x.floor().max(0.0) as u32;
        let y0 = y.floor().max(0.0) as u32;
        let x1 = (x + w).ceil().min(self.width as f32) as u32;
        let y1 = (y + h).ceil().min(self.height as f32) as u32;
        let mut count = 0;
        for py in y0..y1 {
            for px in x0..x1 {
                let [r, g, b, _] = self.pixel(px, py);
                if r > 150 && g > 150 && b > 150 {
                    count += 1;
                }
            }
        }
        count
    }

    fn count_any_color(&self, area: (f32, f32, f32, f32), color: [u8; 4]) -> usize {
        self.count_color(area, color)
    }
}

/// Draws one line of text with the DirectWrite rasterizer at the line box top-left anchor.
fn draw_text(
    canvas: &mut Canvas,
    rasterizer: &mut DirectWriteRasterizer,
    text: &str,
    style: &TextStyle,
    anchor_x: f32,
    anchor_y: f32,
    color: [u8; 4],
) {
    let raster = rasterizer
        .rasterize_line(text, style)
        .expect("DirectWrite rasterization succeeds");
    if raster.is_empty() {
        return;
    }
    canvas.blit_coverage(
        anchor_x.round() as i32 + raster.offset_x,
        anchor_y.round() as i32 + raster.offset_y,
        raster.width,
        raster.height,
        &raster.alpha,
        color,
    );
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    TextInput,
    Button,
    Splitter,
}

#[derive(Clone, Copy, Debug)]
enum ProofKey {
    Tab,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Char(char),
}

struct ProofUi {
    focus: Option<Focus>,
    text: String,
    caret: usize,
    anchor: Option<usize>,
    clipboard: String,
    toggled: bool,
    activations: u32,
    split: f32,
    dragging_splitter: bool,
}

impl ProofUi {
    fn new() -> Self {
        Self {
            focus: Some(Focus::TextInput),
            text: String::new(),
            caret: 0,
            anchor: None,
            clipboard: String::new(),
            toggled: false,
            activations: 0,
            split: 0.5,
            dragging_splitter: false,
        }
    }

    fn selection(&self) -> Option<(usize, usize)> {
        self.anchor.and_then(|anchor| {
            let (low, high) = if anchor <= self.caret {
                (anchor, self.caret)
            } else {
                (self.caret, anchor)
            };
            (low < high).then_some((low, high))
        })
    }

    fn field_layout(&self, rasterizer: &mut DirectWriteRasterizer, scale: f32) -> TextLayout {
        let style = TextStyle::ui(UI_FONT_PX * scale);
        let inner_width = (RECTS.input.2 - 2.0 * INPUT_PAD_X) * scale;
        layout_text(
            rasterizer,
            &self.text,
            &style,
            Some(inner_width),
            false,
            TextAlign::Left,
        )
    }

    fn replace_selection(&mut self, replacement: &str) {
        let (start, end) = self.selection().unwrap_or((self.caret, self.caret));
        self.text.replace_range(start..end, replacement);
        self.caret = start + replacement.len();
        self.anchor = None;
    }

    fn move_caret(&mut self, target: usize, shift: bool) {
        let old = self.caret;
        self.caret = target.min(self.text.len());
        if shift {
            if self.anchor.is_none() {
                self.anchor = Some(old);
            }
        } else {
            self.anchor = None;
        }
    }

    fn prev_boundary(&self, from: usize) -> usize {
        self.text[..from.min(self.text.len())]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, from: usize) -> usize {
        let from = from.min(self.text.len());
        self.text[from..]
            .chars()
            .next()
            .map_or(self.text.len(), |character| from + character.len_utf8())
    }

    fn handle_key(&mut self, key: ProofKey, shift: bool, ctrl: bool) {
        match key {
            ProofKey::Tab => {
                self.dragging_splitter = false;
                self.focus = match (self.focus, shift) {
                    (Some(Focus::TextInput), false) => Some(Focus::Button),
                    (Some(Focus::Button), false) => Some(Focus::Splitter),
                    (Some(Focus::Splitter), false) | (None, false) => Some(Focus::TextInput),
                    (Some(Focus::TextInput), true) | (None, true) => Some(Focus::Splitter),
                    (Some(Focus::Button), true) => Some(Focus::TextInput),
                    (Some(Focus::Splitter), true) => Some(Focus::Button),
                };
                return;
            }
            ProofKey::Escape => {
                if self.selection().is_some() {
                    self.anchor = None;
                } else {
                    self.focus = None;
                    self.dragging_splitter = false;
                }
                return;
            }
            _ => {}
        }
        match self.focus {
            Some(Focus::TextInput) => self.handle_text_key(key, shift, ctrl),
            Some(Focus::Button) => {
                if matches!(key, ProofKey::Enter | ProofKey::Space) {
                    self.activations += 1;
                    self.toggled = !self.toggled;
                }
            }
            Some(Focus::Splitter) => match key {
                ProofKey::Left => self.split = (self.split - 0.05).max(0.1),
                ProofKey::Right => self.split = (self.split + 0.05).min(0.9),
                _ => {}
            },
            None => {}
        }
    }

    fn handle_text_key(&mut self, key: ProofKey, shift: bool, ctrl: bool) {
        match key {
            ProofKey::Char(character) if ctrl => match character.to_ascii_lowercase() {
                'a' => {
                    self.anchor = Some(0);
                    self.caret = self.text.len();
                }
                'c' => {
                    if let Some((start, end)) = self.selection() {
                        self.clipboard = self.text[start..end].to_owned();
                    }
                }
                'x' => {
                    if let Some((start, end)) = self.selection() {
                        self.clipboard = self.text[start..end].to_owned();
                        self.text.replace_range(start..end, "");
                        self.caret = start;
                        self.anchor = None;
                    }
                }
                'v' => {
                    let clipboard = self.clipboard.clone();
                    self.replace_selection(&clipboard);
                }
                _ => {}
            },
            ProofKey::Char(character) => {
                let mut encoded = [0u8; 4];
                let text = character.encode_utf8(&mut encoded);
                self.replace_selection(text);
            }
            ProofKey::Backspace => {
                if self.selection().is_some() {
                    self.replace_selection("");
                } else if self.caret > 0 {
                    let previous = self.prev_boundary(self.caret);
                    self.text.replace_range(previous..self.caret, "");
                    self.caret = previous;
                }
            }
            ProofKey::Delete => {
                if self.selection().is_some() {
                    self.replace_selection("");
                } else if self.caret < self.text.len() {
                    let next = self.next_boundary(self.caret);
                    self.text.replace_range(self.caret..next, "");
                }
            }
            ProofKey::Left => {
                let target = if ctrl {
                    0
                } else {
                    self.prev_boundary(self.caret)
                };
                self.move_caret(target, shift);
            }
            ProofKey::Right => {
                let target = if ctrl {
                    self.text.len()
                } else {
                    self.next_boundary(self.caret)
                };
                self.move_caret(target, shift);
            }
            ProofKey::Home => self.move_caret(0, shift),
            ProofKey::End => {
                let end = self.text.len();
                self.move_caret(end, shift);
            }
            _ => {}
        }
    }

    fn widget_at(x: f32, y: f32, scale: f32) -> Option<Focus> {
        let inside = |rect: (f32, f32, f32, f32)| {
            x >= rect.0 * scale
                && x < (rect.0 + rect.2) * scale
                && y >= rect.1 * scale
                && y < (rect.1 + rect.3) * scale
        };
        if inside(RECTS.input) {
            Some(Focus::TextInput)
        } else if inside(RECTS.button) {
            Some(Focus::Button)
        } else if inside(RECTS.splitter_track) || inside(RECTS.panes) {
            Some(Focus::Splitter)
        } else {
            None
        }
    }

    fn splitter_to(&mut self, x: f32, scale: f32) {
        let track = RECTS.splitter_track;
        let local = (x - track.0 * scale) / (track.2 * scale);
        self.split = (local - 0.008).clamp(0.1, 0.9);
    }

    fn mouse_down(
        &mut self,
        x: f32,
        y: f32,
        shift: bool,
        rasterizer: &mut DirectWriteRasterizer,
        scale: f32,
    ) {
        let target = Self::widget_at(x, y, scale);
        if let Some(focus) = target {
            self.focus = Some(focus);
        }
        match target {
            Some(Focus::TextInput) => {
                let layout = self.field_layout(rasterizer, scale);
                let local_x = x - (RECTS.input.0 + INPUT_PAD_X) * scale;
                let local_y = y - (RECTS.input.1 + INPUT_PAD_Y) * scale;
                let new_caret = layout.hit_test(local_x, local_y);
                self.move_caret(new_caret, shift);
            }
            Some(Focus::Button) => {
                self.activations += 1;
                self.toggled = !self.toggled;
            }
            Some(Focus::Splitter) => {
                self.dragging_splitter = true;
                self.splitter_to(x, scale);
            }
            None => {}
        }
    }

    fn mouse_move(&mut self, x: f32, scale: f32) {
        if self.dragging_splitter {
            self.splitter_to(x, scale);
        }
    }

    fn mouse_up(&mut self) {
        self.dragging_splitter = false;
    }
}

fn render(ui: &ProofUi, rasterizer: &mut DirectWriteRasterizer, scale: f32) -> Canvas {
    let width = (LOGICAL_WIDTH as f32 * scale).round() as u32;
    let height = (LOGICAL_HEIGHT as f32 * scale).round() as u32;
    let mut canvas = Canvas::new(width, height);
    let style = TextStyle::ui(UI_FONT_PX * scale);

    // Text input field.
    let input = RECTS.input;
    let (ix, iy, iw, ih) = (
        input.0 * scale,
        input.1 * scale,
        input.2 * scale,
        input.3 * scale,
    );
    canvas.fill_rect(ix, iy, iw, ih, FIELD_BG);
    let layout = layout_text(
        rasterizer,
        &ui.text,
        &style,
        Some((input.2 - 2.0 * INPUT_PAD_X) * scale),
        false,
        TextAlign::Left,
    );
    let text_origin_x = ix + INPUT_PAD_X * scale;
    let text_origin_y = iy + INPUT_PAD_Y * scale;
    if let Some((start, end)) = ui.selection() {
        for (rx, ry, rw, rh) in layout.selection_rects(start, end) {
            canvas.fill_rect(text_origin_x + rx, text_origin_y + ry, rw, rh, SELECTION);
        }
    }
    for line in &layout.lines {
        draw_text(
            &mut canvas,
            rasterizer,
            &line.text,
            &style,
            text_origin_x + line.x,
            text_origin_y + line.y,
            TEXT_COLOR,
        );
    }
    if ui.focus == Some(Focus::TextInput) {
        let caret_x = text_origin_x + layout.caret_x(ui.caret);
        canvas.fill_rect(
            caret_x.round(),
            text_origin_y,
            scale.max(1.0).round(),
            layout.line_height,
            CARET,
        );
    }
    canvas.stroke_rect(ix, iy, iw, ih, scale.max(1.0), FIELD_BORDER);
    if ui.focus == Some(Focus::TextInput) {
        let t = (2.0 * scale).round().max(2.0);
        canvas.stroke_rect(ix - t, iy - t, iw + 2.0 * t, ih + 2.0 * t, t, FOCUS_RING);
    }

    // Button.
    let button = RECTS.button;
    let (bx, by, bw, bh) = (
        button.0 * scale,
        button.1 * scale,
        button.2 * scale,
        button.3 * scale,
    );
    let button_color = if ui.toggled { BUTTON_ACTIVE } else { BUTTON_BG };
    canvas.fill_rect(bx, by, bw, bh, button_color);
    let button_layout = layout_text(
        rasterizer,
        "Apply",
        &style,
        Some(bw),
        false,
        TextAlign::Center,
    );
    let button_text_y = by + (bh - button_layout.height) * 0.5;
    for line in &button_layout.lines {
        draw_text(
            &mut canvas,
            rasterizer,
            &line.text,
            &style,
            bx + line.x,
            button_text_y + line.y,
            TEXT_COLOR,
        );
    }
    if ui.focus == Some(Focus::Button) {
        let t = (2.0 * scale).round().max(2.0);
        canvas.stroke_rect(
            bx - t - 2.0,
            by - t - 2.0,
            bw + 2.0 * (t + 2.0),
            bh + 2.0 * (t + 2.0),
            t,
            FOCUS_RING,
        );
    }

    // Splitter panes and drag handle.
    let panes = RECTS.panes;
    let (px, py, pw, ph) = (
        panes.0 * scale,
        panes.1 * scale,
        panes.2 * scale,
        panes.3 * scale,
    );
    let track = RECTS.splitter_track;
    let (tx, ty, tw, th) = (
        track.0 * scale,
        track.1 * scale,
        track.2 * scale,
        track.3 * scale,
    );
    let handle_width = 4.0 * scale;
    let usable = tw - handle_width;
    let divider_x = tx + usable * ui.split;
    canvas.fill_rect(px, py, divider_x - px, ph, PANE_LEFT);
    canvas.fill_rect(
        divider_x + handle_width,
        py,
        (px + pw) - (divider_x + handle_width),
        ph,
        PANE_RIGHT,
    );
    canvas.fill_rect(divider_x, ty + th * 0.25, handle_width, th * 0.5, DIVIDER);
    if ui.focus == Some(Focus::Splitter) {
        let t = (2.0 * scale).round().max(2.0);
        canvas.stroke_rect(tx - t, ty - t, tw + 2.0 * t, th + 2.0 * t, t, FOCUS_RING);
    }
    canvas
}

fn type_text(ui: &mut ProofUi, text: &str) {
    for character in text.chars() {
        ui.handle_key(ProofKey::Char(character), false, false);
    }
}

#[test]
fn spike_b_text_input_caret_selection_clipboard_and_widgets() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    let mut dpi_evidence = Vec::new();

    for scale in [1.0f32, 1.5f32] {
        let style = TextStyle::ui(UI_FONT_PX * scale);
        let sample = "OChart 123.45";
        let raster = rasterizer
            .rasterize_line(sample, &style)
            .expect("sample rasterizes");
        let lit = raster.alpha.iter().filter(|value| **value > 0).count();
        let soft = raster
            .alpha
            .iter()
            .filter(|value| **value > 0 && **value < 255)
            .count();
        let metrics = rasterizer.measure_line(sample, &style);
        assert!(lit > 100, "scale {scale}: expected glyph ink, got {lit}");
        assert!(
            soft > 20,
            "scale {scale}: expected antialiased edge coverage, got {soft}"
        );

        let mut ui = ProofUi::new();
        assert_eq!(ui.focus, Some(Focus::TextInput));

        // Typing inserts text at the caret.
        type_text(&mut ui, "OChart 123.45");
        assert_eq!(ui.text, "OChart 123.45");
        assert_eq!(ui.caret, 13);
        assert!(ui.selection().is_none());

        let field_inside = (
            (RECTS.input.0 + 2.0) * scale,
            (RECTS.input.1 + 2.0) * scale,
            (RECTS.input.2 - 4.0) * scale,
            (RECTS.input.3 - 4.0) * scale,
        );
        let canvas = render(&ui, &mut rasterizer, scale);
        let ink = canvas.count_bright(field_inside);
        assert!(
            ink > 80,
            "scale {scale}: expected text ink in the field, got {ink}"
        );
        let focused_field_ring = canvas.count_any_color(
            (
                0.0,
                0.0,
                (RECTS.input.0 + RECTS.input.2 + 12.0) * scale,
                (RECTS.input.1 + RECTS.input.3 + 12.0) * scale,
            ),
            FOCUS_RING,
        );
        assert!(
            focused_field_ring > 0,
            "scale {scale}: focused text input needs a focus ring"
        );

        // Ctrl+A selects everything; the selection is painted using layout selection rects.
        ui.handle_key(ProofKey::Char('a'), false, true);
        assert_eq!(ui.selection(), Some((0, 13)));
        let layout = ui.field_layout(&mut rasterizer, scale);
        let rects = layout.selection_rects(0, 13);
        assert_eq!(rects.len(), 1);
        let canvas = render(&ui, &mut rasterizer, scale);
        let selection_pixels = canvas.count_any_color(field_inside, SELECTION);
        let selection_floor = (500.0 * scale * scale) as usize;
        assert!(
            selection_pixels > selection_floor,
            "scale {scale}: selection highlight missing ({selection_pixels})"
        );

        // Ctrl+C copies, End clears the selection and moves the caret, Ctrl+V pastes.
        ui.handle_key(ProofKey::Char('c'), false, true);
        assert_eq!(ui.clipboard, "OChart 123.45");
        ui.handle_key(ProofKey::End, false, false);
        assert_eq!(ui.caret, 13);
        assert!(ui.selection().is_none());
        ui.handle_key(ProofKey::Char('v'), false, true);
        assert_eq!(ui.text, "OChart 123.45OChart 123.45");
        assert_eq!(ui.caret, 26);
        ui.handle_key(ProofKey::Backspace, false, false);
        assert_eq!(ui.text.len(), 25);
        assert_eq!(ui.caret, 25);

        // Ctrl+A then Ctrl+X cuts the whole field, leaving it empty; Ctrl+V restores it.
        ui.handle_key(ProofKey::Char('a'), false, true);
        let canvas = render(&ui, &mut rasterizer, scale);
        assert!(canvas.count_any_color(field_inside, SELECTION) > 0);
        ui.handle_key(ProofKey::Char('x'), false, true);
        assert!(ui.text.is_empty());
        assert_eq!(ui.caret, 0);
        assert!(ui.selection().is_none());
        assert_eq!(ui.clipboard.len(), 25);
        ui.handle_key(ProofKey::Char('v'), false, true);
        assert_eq!(ui.text.len(), 25);
        assert_eq!(ui.clipboard.len(), 25);

        // Reset to the sample text for caret/hit-testing and selection-by-keyboard checks.
        ui.text.clear();
        ui.caret = 0;
        ui.anchor = None;
        type_text(&mut ui, "OChart 123.45");

        // Clicking at the computed caret x places the caret on that character boundary.
        let layout = ui.field_layout(&mut rasterizer, scale);
        let click_x = (RECTS.input.0 + INPUT_PAD_X) * scale + layout.caret_x(5);
        let click_y = (RECTS.input.1 + INPUT_PAD_Y + layout.line_height * 0.5) * scale;
        ui.mouse_down(click_x + 0.25, click_y, false, &mut rasterizer, scale);
        assert_eq!(
            ui.caret, 5,
            "scale {scale}: click hit-test should place the caret at byte 5"
        );
        assert_eq!(ui.focus, Some(Focus::TextInput));

        // Shift+Right extends a selection; new typing replaces it.
        ui.handle_key(ProofKey::Right, true, false);
        assert_eq!(ui.caret, 6);
        assert_eq!(ui.selection(), Some((5, 6)));
        ui.handle_key(ProofKey::Char('_'), false, false);
        assert_eq!(ui.text, "OChar_ 123.45");
        assert_eq!(ui.caret, 6);
        assert!(ui.selection().is_none());
        ui.handle_key(ProofKey::Backspace, false, false);
        assert_eq!(ui.text, "OChar 123.45");
        assert_eq!(ui.caret, 5);
        ui.handle_key(ProofKey::Delete, false, false);
        assert_eq!(ui.text, "OChar123.45");
        assert_eq!(ui.caret, 5);
        ui.handle_key(ProofKey::Home, false, false);
        assert_eq!(ui.caret, 0);
        ui.handle_key(ProofKey::End, false, false);
        assert_eq!(ui.caret, ui.text.len());

        // Focus order: TextInput -> Button -> Splitter -> TextInput, Shift+Tab reverses it.
        ui.handle_key(ProofKey::Tab, false, false);
        assert_eq!(ui.focus, Some(Focus::Button));
        let canvas = render(&ui, &mut rasterizer, scale);
        let button_ring = canvas.count_any_color(
            (
                (RECTS.button.0 - 8.0) * scale,
                (RECTS.button.1 - 8.0) * scale,
                (RECTS.button.2 + 16.0) * scale,
                (RECTS.button.3 + 16.0) * scale,
            ),
            FOCUS_RING,
        );
        assert!(
            button_ring > 0,
            "scale {scale}: focused button needs a focus ring"
        );
        let unfocused_field_ring = canvas.count_any_color(
            (
                0.0,
                0.0,
                (RECTS.input.0 + RECTS.input.2 + 12.0) * scale,
                (RECTS.input.1 + RECTS.input.3 + 12.0) * scale,
            ),
            FOCUS_RING,
        );
        assert_eq!(unfocused_field_ring, 0, "focus ring must move with focus");

        // Enter activates the focused button and toggles its visual state.
        ui.handle_key(ProofKey::Enter, false, false);
        assert_eq!(ui.activations, 1);
        assert!(ui.toggled);
        let canvas = render(&ui, &mut rasterizer, scale);
        let button_center = (
            ((RECTS.button.0 + 6.0) * scale) as u32,
            ((RECTS.button.1 + 6.0) * scale) as u32,
        );
        assert_eq!(
            canvas.pixel(button_center.0, button_center.1),
            BUTTON_ACTIVE
        );

        ui.handle_key(ProofKey::Tab, false, false);
        assert_eq!(ui.focus, Some(Focus::Splitter));
        ui.handle_key(ProofKey::Tab, false, false);
        assert_eq!(ui.focus, Some(Focus::TextInput));
        ui.handle_key(ProofKey::Tab, true, false);
        assert_eq!(ui.focus, Some(Focus::Splitter));

        // Splitter keyboard and mouse drag adjust the ratio and move the rendered divider.
        let before_keyboard = ui.split;
        ui.handle_key(ProofKey::Right, false, false);
        assert!((ui.split - (before_keyboard + 0.05)).abs() < 1e-6);
        ui.handle_key(ProofKey::Left, false, false);
        assert!((ui.split - before_keyboard).abs() < 1e-6);

        let track_x = (RECTS.splitter_track.0 + RECTS.splitter_track.2 * 0.5) * scale;
        let track_y = (RECTS.splitter_track.1 + RECTS.splitter_track.3 * 0.5) * scale;
        ui.mouse_down(track_x, track_y, false, &mut rasterizer, scale);
        assert!(ui.dragging_splitter);
        ui.mouse_move(track_x + 70.0 * scale, scale);
        ui.mouse_up();
        assert!(!ui.dragging_splitter);
        assert!(
            ui.split > 0.6,
            "scale {scale}: drag should move the splitter right ({})",
            ui.split
        );
        let canvas = render(&ui, &mut rasterizer, scale);
        let divider_x = ((RECTS.splitter_track.0 * scale)
            + (RECTS.splitter_track.2 * scale - 4.0 * scale) * ui.split
            + 1.0 * scale) as u32;
        let divider_y = ((RECTS.splitter_track.1 + RECTS.splitter_track.3 * 0.5) * scale) as u32;
        assert_eq!(canvas.pixel(divider_x, divider_y), DIVIDER);

        // Clicking the button with the mouse also activates it and toggles it back.
        let button_x = (RECTS.button.0 + RECTS.button.2 * 0.5) * scale;
        let button_y = (RECTS.button.1 + RECTS.button.3 * 0.5) * scale;
        ui.mouse_down(button_x, button_y, false, &mut rasterizer, scale);
        assert_eq!(ui.activations, 2);
        assert!(!ui.toggled);
        assert_eq!(ui.focus, Some(Focus::Button));
        // Space activates the focused button like Enter.
        ui.handle_key(ProofKey::Space, false, false);
        assert_eq!(ui.activations, 3);
        assert!(ui.toggled);

        // Escape clears the selection first, then focus; no focus ring is painted without focus.
        ui.handle_key(ProofKey::Escape, false, false);
        assert_eq!(ui.focus, None);
        let canvas = render(&ui, &mut rasterizer, scale);
        let any_ring = canvas.count_any_color(
            (0.0, 0.0, canvas.width as f32, canvas.height as f32),
            FOCUS_RING,
        );
        assert_eq!(
            any_ring, 0,
            "scale {scale}: no focus ring when nothing is focused"
        );

        // Ellipsized label layout with DirectWrite metrics stays inside its width.
        let narrow = layout_text_ellipsized(
            &mut rasterizer,
            "OChart 123.45",
            &style,
            Some(70.0 * scale),
            false,
            TextAlign::Right,
            true,
        );
        assert!(narrow.lines[0].text.ends_with('\u{2026}'));
        assert!(narrow.lines[0].width <= 70.0 * scale + 0.001);

        dpi_evidence.push(format!(
            "dpi={}% style_px={:.1} line_height={:.2} advance={:.2} raster={}x{} ink={} soft={} clicked_caret={} selection_px={} split={:.2}",
            (scale * 100.0).round(),
            style.size_px,
            metrics.line_height,
            metrics.width,
            raster.width,
            raster.height,
            lit,
            soft,
            5,
            selection_pixels,
            ui.split
        ));
    }

    for line in &dpi_evidence {
        println!("spike-b proof: {line}");
    }
}

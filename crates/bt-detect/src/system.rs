use std::path::Path;

use bt_num::saturate;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub fn area(&self) -> i64 {
        i64::from(self.width().max(0)) * i64::from(self.height().max(0))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Span {
    start: u32,
    len: u32,
}

#[derive(Default)]
struct Text {
    buffer: String,
}

impl Text {
    fn clear(&mut self) {
        self.buffer.clear();
    }

    fn push(&mut self, text: &str) -> Span {
        let start = saturate::<u32, _>(self.buffer.len());
        self.buffer.push_str(text);
        Span {
            start,
            len: saturate::<u32, _>(text.len()),
        }
    }

    fn push_utf16(&mut self, text: &[u16]) -> Span {
        let start = saturate::<u32, _>(self.buffer.len());
        let end = text
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(text.len());
        self.buffer.extend(
            char::decode_utf16(text[..end].iter().copied()).map(|ch| ch.unwrap_or('\u{fffd}')),
        );
        Span {
            start,
            len: saturate::<u32, _>(self.buffer.len()) - start,
        }
    }

    fn get(&self, span: Span) -> &str {
        &self.buffer[saturate::<usize, _>(span.start)..saturate::<usize, _>(span.start + span.len)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    name: Span,
}

#[derive(Default)]
pub struct ProcessList {
    items: Vec<Process>,
    text: Text,
}

impl ProcessList {
    pub fn clear(&mut self) {
        self.items.clear();
        self.text.clear();
    }

    pub fn push(&mut self, pid: u32, parent: u32, name: &str) {
        let name = self.text.push(name);
        self.items.push(Process { pid, parent, name });
    }

    pub fn push_utf16(&mut self, pid: u32, parent: u32, name: &[u16]) {
        let name = self.text.push_utf16(name);
        self.items.push(Process { pid, parent, name });
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Process> {
        self.items.get(index)
    }

    #[must_use]
    pub fn name(&self, process: &Process) -> &str {
        self.text.get(process.name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Process> {
        self.items.iter()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub hwnd: isize,
    pub pid: u32,
    pub visible: bool,
    pub cloaked: bool,
    pub owner: isize,
    pub rect: Rect,
    pub monitor: Rect,
    pub style: WindowStyle,
    class: Span,
    title: Span,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowStyle {
    pub tool: bool,
    pub maximized: bool,
    pub bordered: bool,
}

impl Window {
    pub fn new(hwnd: isize, pid: u32, rect: Rect, monitor: Rect) -> Window {
        Window {
            hwnd,
            pid,
            visible: true,
            rect,
            monitor,
            ..Window::default()
        }
    }
}

#[derive(Default)]
pub struct WindowList {
    items: Vec<Window>,
    text: Text,
}

impl WindowList {
    pub fn clear(&mut self) {
        self.items.clear();
        self.text.clear();
    }

    pub fn push(&mut self, mut window: Window, class: &str, title: &str) {
        window.class = self.text.push(class);
        window.title = self.text.push(title);
        self.items.push(window);
    }

    pub fn push_utf16(&mut self, mut window: Window, class: &[u16], title: &[u16]) {
        window.class = self.text.push_utf16(class);
        window.title = self.text.push_utf16(title);
        self.items.push(window);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub fn class(&self, window: &Window) -> &str {
        self.text.get(window.class)
    }

    #[must_use]
    pub fn title(&self, window: &Window) -> &str {
        self.text.get(window.title)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Window> {
        self.items.iter()
    }
}

pub trait Watch: Send {
    fn exited(&self) -> bool;
    fn raw(&self) -> isize;
}

pub trait System: Send {
    fn own_pid(&self) -> u32;
    fn processes(&mut self, out: &mut ProcessList);
    fn windows(&mut self, out: &mut WindowList);
    fn foreground(&mut self) -> isize;
    fn d3d_fullscreen(&mut self) -> bool;
    fn exe_path(&mut self, pid: u32) -> Option<String>;
    fn graphics_api(&mut self, pid: u32) -> Option<bool>;
    fn gpu_3d(&mut self, pid: u32) -> Option<f64>;
    fn release_gpu(&mut self, pid: u32);
    fn product_name(&mut self, exe: &str) -> Option<String>;
    fn read_file(&mut self, path: &Path, limit: usize) -> Option<Vec<u8>>;
    fn watch(&mut self, pid: u32) -> Option<Box<dyn Watch>>;
}

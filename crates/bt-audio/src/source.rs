use bt_core::clock::Hns;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    System,
    Game,
    Microphone,
    ExtraApps,
}

pub(crate) struct Capture<'buf> {
    pub time: Hns,
    pub arrival: Hns,
    pub rate: u32,
    pub stereo: &'buf [f32],
    pub discontinuity: bool,
}

impl Capture<'_> {
    pub(crate) fn frames(&self) -> usize {
        self.stereo.len() / 2
    }
}

pub(crate) enum Poll<'buf> {
    Data(Capture<'buf>),
    Idle { now: Hns },
    Stopped,
}

pub(crate) trait Source: Send {
    fn kind(&self) -> SourceKind;
    fn poll(&mut self) -> Poll<'_>;
}

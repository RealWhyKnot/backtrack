use bt_core::clock::Hns;
use bt_core::ipc::Status;

pub(crate) const LIVE_INTERVAL: Hns = Hns(Hns::PER_SECOND);

#[derive(Default)]
pub(crate) struct Publisher {
    last: Option<Status>,
    sent_at: Option<Hns>,
    offered_at: Option<Hns>,
}

impl Publisher {
    pub(crate) fn offer(&mut self, status: Status, now: Hns) -> Option<Status> {
        self.offered_at = Some(now);
        let send = match &self.last {
            None => true,
            Some(last) if steady(last) != steady(&status) => true,
            Some(last) if live_differs(last, &status) => self
                .sent_at
                .is_none_or(|sent| now.0 - sent.0 >= LIVE_INTERVAL.0),
            Some(_) => false,
        };
        if !send {
            return None;
        }
        self.last = Some(status.clone());
        self.sent_at = Some(now);
        Some(status)
    }

    pub(crate) fn next_live_at(&self) -> Option<Hns> {
        let from = self.sent_at.max(self.offered_at)?;
        Some(Hns(from.0 + LIVE_INTERVAL.0))
    }
}

fn steady(status: &Status) -> Status {
    Status {
        buffered_seconds: 0.0,
        buffer_bytes: 0,
        dropped_frames: 0,
        ..status.clone()
    }
}

fn live_differs(left: &Status, right: &Status) -> bool {
    left.buffered_seconds.to_bits() != right.buffered_seconds.to_bits()
        || left.buffer_bytes != right.buffer_bytes
        || left.dropped_frames != right.dropped_frames
}

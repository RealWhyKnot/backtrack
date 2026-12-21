use bt_core::media::TrackRole;
use bt_num::saturate;

use crate::source::SourceKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrackPlan {
    pub id: u32,
    pub role: TrackRole,
    pub inputs: Vec<SourceKind>,
}

pub(crate) fn plan_tracks(
    sources: &[SourceKind],
    separate_tracks: bool,
    first_track_id: u32,
) -> Vec<TrackPlan> {
    if sources.is_empty() {
        return Vec::new();
    }
    let mut plans = vec![TrackPlan {
        id: first_track_id,
        role: TrackRole::Mix,
        inputs: sources.to_vec(),
    }];
    if !separate_tracks || sources.len() == 1 {
        return plans;
    }
    let loopback = sources
        .iter()
        .find(|kind| matches!(kind, SourceKind::Game | SourceKind::System));
    if let Some(kind) = loopback {
        let role = if *kind == SourceKind::Game {
            TrackRole::Game
        } else {
            TrackRole::System
        };
        plans.push(TrackPlan {
            id: first_track_id + saturate::<u32, _>(plans.len()),
            role,
            inputs: vec![*kind],
        });
    }
    if sources.contains(&SourceKind::ExtraApps) {
        plans.push(TrackPlan {
            id: first_track_id + saturate::<u32, _>(plans.len()),
            role: TrackRole::ExtraApps,
            inputs: vec![SourceKind::ExtraApps],
        });
    }
    if sources.contains(&SourceKind::Microphone) {
        plans.push(TrackPlan {
            id: first_track_id + saturate::<u32, _>(plans.len()),
            role: TrackRole::Microphone,
            inputs: vec![SourceKind::Microphone],
        });
    }
    plans
}
